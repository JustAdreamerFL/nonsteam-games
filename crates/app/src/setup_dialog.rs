use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::sgdb;
use std::rc::Rc;

use crate::i18n::tr;
use crate::ui_common;
use crate::{UiRefs, rebuild_menu, ui_builder};

pub fn open_setup_dialog(refs: &Rc<UiRefs>) {
    let builder = ui_builder("setup");
    let dialog: adw::Dialog = builder.object("setup_dialog").expect("setup dialog");
    let welcome_group: adw::PreferencesGroup =
        builder.object("welcome_group").expect("welcome group");
    let link_row: adw::ActionRow = builder.object("link_row").expect("link row");
    let link_button: gtk::LinkButton = builder.object("link_button").expect("link button");
    let key_row: adw::PasswordEntryRow = builder.object("key_row").expect("key row");
    let status_row: adw::ActionRow = builder.object("status_row").expect("status row");
    let skip: gtk::Button = builder.object("skip_button").expect("skip button");
    let save: gtk::Button = builder.object("save_button").expect("save button");

    dialog.set_title(&tr("SteamGridDB artwork"));
    welcome_group.set_title(&tr("Welcome to nonsteam games"));
    welcome_group.set_description(Some(&tr(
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
        move |_| {
            let key = key_row.text().trim().to_string();
            if key.is_empty() {
                status_row.set_title(&tr("Paste your API key first."));
                status_row.set_visible(true);
                return;
            }
            status_row.set_title(&tr("Checking key…"));
            status_row.set_visible(true);
            key_row.set_sensitive(false);
            save.set_sensitive(false);
            let dialog = dialog.clone();
            let refs = refs.clone();
            let status_row = status_row.clone();
            let key_row = key_row.clone();
            let save = save.clone();
            ui_common::run_async(
                move || sgdb::validate_key(&key),
                move |valid| {
                    key_row.set_sensitive(true);
                    if valid {
                        if let Err(error) = sgdb::save_key(key_row.text().trim()) {
                            status_row.set_title(&format!("{}: {error}", tr("Save key")));
                            save.set_sensitive(true);
                            return;
                        }
                        status_row.set_title(&tr("Key saved. SteamGridDB artwork is ready."));
                        ui_common::toast(&refs.toast, &tr("SteamGridDB API key saved"));
                        rebuild_menu(&refs);
                        dialog.close();
                    } else {
                        status_row.set_title(&tr(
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
    ui_common::fit_dialog_to_content(&dialog, refs.window.height(), 360, 24);
    crate::track_dialog(&dialog);
    dialog.present(Some(&refs.window));
}
