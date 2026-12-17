use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::sgdb;
use std::rc::Rc;

use crate::i18n::tr;
use crate::ui_common;
use crate::{UiRefs, rebuild_menu, ui_builder};

/// Open the SteamGridDB key dialog on `parent`, so a dialog that led here
/// (Preferences, or the edit sheet) stays open underneath and the user
/// returns to it when this closes. `on_closed` runs after the key state was
/// re-read by the caller, never by this dialog.
pub fn open_setup_dialog(
    refs: &Rc<UiRefs>,
    parent: &impl IsA<gtk::Widget>,
    on_closed: impl Fn() + 'static,
    on_saved: impl Fn() + 'static,
) {
    let builder = ui_builder("setup");
    let dialog: adw::Dialog = builder.object("setup_dialog").expect("setup dialog");
    let setup_title: adw::WindowTitle = builder.object("setup_title").expect("setup title");
    let key_group: adw::PreferencesGroup = builder.object("key_group").expect("key group");
    let link_row: adw::ActionRow = builder.object("link_row").expect("link row");
    let link_button: gtk::LinkButton = builder.object("link_button").expect("link button");
    let key_row: adw::PasswordEntryRow = builder.object("key_row").expect("key row");
    let status_row: adw::ActionRow = builder.object("status_row").expect("status row");
    let skip: gtk::Button = builder.object("skip_button").expect("skip button");
    let save: gtk::Button = builder.object("save_button").expect("save button");

    dialog.set_title(&tr("SteamGridDB artwork"));
    setup_title.set_title(&tr("SteamGridDB artwork"));
    key_group.set_title(&tr("SteamGridDB API key"));
    key_group.set_description(Some(&tr(
        "SteamGridDB provides better artwork. Paste your API key below, or skip and keep plain Steam artwork.",
    )));
    link_row.set_title(&tr("Get API key manually"));
    link_button.set_label(&tr("Open"));
    key_row.set_title(&tr("API key"));
    skip.set_label(&tr("Skip for now"));
    save.set_label(&tr("Save key"));
    status_row.set_visible(false);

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
        let status_row = status_row.clone();
        let save = save.clone();
        let refs = refs.clone();
        let on_saved = Rc::new(on_saved);
        move |_| {
            let key = key_row.text().trim().to_string();
            if key.is_empty() {
                status_row.set_title(&tr("Paste your API key first."));
                status_row.set_visible(true);
                // The row was hidden at present time, so the sheet measured
                // without it. Growing it now keeps the footer from covering
                // the status text.
                ui_common::fit_dialog_to_content_later(&dialog);
                return;
            }
            status_row.set_title(&tr("Checking key…"));
            status_row.set_visible(true);
            ui_common::fit_dialog_to_content_later(&dialog);
            key_row.set_sensitive(false);
            save.set_sensitive(false);
            let dialog = dialog.clone();
            let refs = refs.clone();
            let status_row = status_row.clone();
            let key_row = key_row.clone();
            let save = save.clone();
            let on_saved = on_saved.clone();
            ui_common::run_async(
                move || sgdb::validate_key(&key),
                move |valid| {
                    key_row.set_sensitive(true);
                    if valid {
                        if let Err(error) = sgdb::save_key(key_row.text().trim()) {
                            status_row.set_title(&format!("{}: {error}", tr("Save key")));
                            save.set_sensitive(true);
                            ui_common::fit_dialog_to_content_later(&dialog);
                            return;
                        }
                        status_row.set_title(&tr("Key saved. SteamGridDB artwork is ready."));
                        dialog.close();
                        on_saved();
                        rebuild_menu(&refs);
                    } else {
                        status_row.set_title(&tr(
                            "That key didn't work. Check it and your connection, or skip.",
                        ));
                        save.set_sensitive(true);
                        ui_common::fit_dialog_to_content_later(&dialog);
                    }
                },
            );
        }
    });

    let on_closed = Rc::new(on_closed);
    dialog.connect_closed({
        let refs = refs.clone();
        move |_| {
            sgdb::mark_setup_dismissed();
            rebuild_menu(&refs);
            on_closed();
        }
    });
    crate::present_dialog("setup", &dialog, parent);
    ui_common::fit_dialog_to_content_later(&dialog);
}
