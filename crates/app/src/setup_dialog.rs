use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::sgdb;
use std::rc::Rc;

use crate::i18n::tr;
use crate::ui_common;
use crate::{rebuild_menu, UiRefs};

pub fn open_setup_dialog(refs: &Rc<UiRefs>) {
    let dialog = adw::Window::builder()
        .title(tr("SteamGridDB artwork"))
        .transient_for(&refs.window)
        .modal(true)
        .default_width(560)
        .default_height(680)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new(&tr("SteamGridDB artwork"), "");
    header.set_title_widget(Some(&title));
    toolbar.add_top_bar(&header);

    let page = adw::StatusPage::builder()
        .title(tr("Welcome to nonsteam games"))
        .description(tr(
            "SteamGridDB provides better artwork. Get your API key automatically with Steam, or skip and keep plain Steam artwork.",
        ))
        .icon_name("image-x-generic-symbolic")
        .build();
    let inner = gtk::Box::new(gtk::Orientation::Vertical, 12);
    inner.set_size_request(380, -1);
    inner.set_halign(gtk::Align::Center);
    inner.set_margin_top(12);
    inner.set_margin_bottom(12);
    inner.set_margin_start(12);
    inner.set_margin_end(12);

    let automatic = gtk::Button::with_label(&tr("Get API key automatically"));
    automatic.add_css_class("pill");
    automatic.set_halign(gtk::Align::Center);
    automatic.set_tooltip_text(Some(&tr(
        "Guided: sign in with Steam and the key is imported automatically.",
    )));
    automatic.set_sensitive(false);
    automatic.set_visible(false);
    automatic.connect_clicked({
        let status = gtk::Label::new(None);
        move |_| {
            let _ = &status;
        }
    });
    inner.append(&automatic);
    let unavailable = gtk::Label::new(Some(&tr(
        "Automated API key retrieval is not available on this system.",
    )));
    unavailable.add_css_class("dim-label");
    unavailable.set_wrap(true);
    unavailable.set_justify(gtk::Justification::Center);
    inner.append(&unavailable);

    let hint = gtk::Label::new(Some(&tr("Or paste an existing API key")));
    hint.add_css_class("dim-label");
    hint.set_halign(gtk::Align::Center);
    inner.append(&hint);
    let link = gtk::LinkButton::with_label(
        "https://www.steamgriddb.com/profile/preferences/api",
        &tr("Get API key manually"),
    );
    link.set_halign(gtk::Align::Center);
    inner.append(&link);

    let key_list = gtk::ListBox::new();
    key_list.set_selection_mode(gtk::SelectionMode::None);
    key_list.add_css_class("boxed-list");
    key_list.set_hexpand(true);
    let key_row = adw::PasswordEntryRow::builder()
        .title(tr("SteamGridDB API key"))
        .build();
    key_list.append(&key_row);
    inner.append(&key_list);

    let status = ui_common::status_label("");
    status.set_halign(gtk::Align::Center);
    status.set_justify(gtk::Justification::Center);
    inner.append(&status);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::Center);
    actions.set_margin_top(8);
    let skip = gtk::Button::with_label(&tr("Skip for now"));
    let save = gtk::Button::with_label(&tr("Save key"));
    save.add_css_class("suggested-action");
    save.set_sensitive(false);
    actions.append(&skip);
    actions.append(&save);
    inner.append(&actions);

    page.set_child(Some(&inner));
    toolbar.set_content(Some(&page));
    dialog.set_content(Some(&toolbar));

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

    dialog.connect_close_request({
        let refs = refs.clone();
        move |_| {
            sgdb::mark_setup_dismissed();
            rebuild_menu(&refs);
            gtk::glib::Propagation::Proceed
        }
    });
    dialog.present();
}
