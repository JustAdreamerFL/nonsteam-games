use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::sgdb;
use std::rc::Rc;

use crate::i18n::tr;
use crate::ui_common;
use crate::{UiRefs, rebuild_menu};

pub fn open_setup_dialog(refs: &Rc<UiRefs>) {
    let dialog = adw::Dialog::builder()
        .title(tr("SteamGridDB artwork"))
        .content_width(520)
        .content_height(400)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar.add_top_bar(&header);

    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title(tr("Welcome to nonsteam games"))
        .description(tr(
            "SteamGridDB provides better artwork. Paste your API key below, or skip and keep plain Steam artwork.",
        ))
        .build();

    let link_row = adw::ActionRow::builder()
        .title(tr("Get API key manually"))
        .subtitle("steamgriddb.com/profile/preferences/api")
        .build();
    let link = gtk::LinkButton::with_label(
        "https://www.steamgriddb.com/profile/preferences/api",
        &tr("Open"),
    );
    link.set_valign(gtk::Align::Center);
    link_row.add_suffix(&link);
    group.add(&link_row);

    let key_list = gtk::ListBox::new();
    key_list.set_selection_mode(gtk::SelectionMode::None);
    key_list.add_css_class("boxed-list");
    key_list.set_hexpand(true);
    let key_row = adw::PasswordEntryRow::builder()
        .title(tr("API key"))
        .build();
    key_list.append(&key_row);
    group.add(&key_list);

    let status = ui_common::status_label("");
    status.set_margin_top(12);
    status.set_margin_bottom(12);
    group.add(&status);
    page.add(&group);
    toolbar.set_content(Some(&page));

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::End);
    actions.set_margin_top(10);
    actions.set_margin_bottom(10);
    actions.set_margin_start(18);
    actions.set_margin_end(18);
    let skip = gtk::Button::with_label(&tr("Skip for now"));
    let save = gtk::Button::with_label(&tr("Save key"));
    save.add_css_class("suggested-action");
    save.set_sensitive(false);
    actions.append(&skip);
    actions.append(&save);
    toolbar.add_bottom_bar(&actions);

    dialog.set_child(Some(&toolbar));

    key_row.connect_changed({
        let save = save.clone();
        move |row| save.set_sensitive(!row.text().trim().is_empty())
    });

    skip.connect_clicked({
        let dialog = dialog.clone();
        move |_| {
            dialog.close();
        }
    });

    save.connect_clicked({
        let dialog = dialog.clone();
        let key_row = key_row.clone();
        let status = status.clone();
        let save = save.clone();
        let refs = refs.clone();
        move |_| {
            let key = key_row.text().trim().to_string();
            if key.is_empty() {
                status.set_text(&tr("Paste your API key first."));
                return;
            }
            status.set_text(&tr("Checking key…"));
            key_row.set_sensitive(false);
            save.set_sensitive(false);
            let dialog = dialog.clone();
            let refs = refs.clone();
            let status = status.clone();
            let key_row = key_row.clone();
            let save = save.clone();
            ui_common::run_async(
                move || sgdb::validate_key(&key),
                move |valid| {
                    key_row.set_sensitive(true);
                    if valid {
                        if let Err(error) = sgdb::save_key(&key_row.text().trim()) {
                            status.set_text(&format!("{}: {error}", tr("Save key")));
                            save.set_sensitive(true);
                            return;
                        }
                        status.set_text(&tr("Key saved. SteamGridDB artwork is ready."));
                        ui_common::toast(&refs.toast, &tr("SteamGridDB API key saved"));
                        rebuild_menu(&refs);
                        dialog.close();
                    } else {
                        status.set_text(&tr(
                            "That key didn't work. Check it and your connection, or skip.",
                        ));
                        save.set_sensitive(true);
                    }
                },
            );
        }
    });

    dialog.connect_closed({
        let refs = refs.clone();
        move |_| {
            sgdb::mark_setup_dismissed();
            rebuild_menu(&refs);
        }
    });
    dialog.present(Some(&refs.window));
}
