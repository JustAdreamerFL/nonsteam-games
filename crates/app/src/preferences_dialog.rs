use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::sgdb;
use std::rc::Rc;

use crate::i18n::tr;
use crate::setup_dialog;
use crate::{UiRefs, ui_builder};

pub fn open_preferences_dialog(refs: &Rc<UiRefs>) {
    let builder = ui_builder("preferences");
    let dialog: adw::PreferencesDialog = builder
        .object("preferences_dialog")
        .expect("preferences dialog");
    let group: adw::PreferencesGroup = builder.object("sgdb_group").expect("sgdb group");
    let key_row: adw::ActionRow = builder.object("key_row").expect("key row");
    let setup: gtk::Button = builder.object("setup_button").expect("setup button");

    let has_key = sgdb::has_key();
    dialog.set_title(&tr("Preferences"));
    group.set_title(&tr("SteamGridDB"));
    group.set_description(Some(&tr(
        "SteamGridDB provides better artwork for non-Steam shortcuts.",
    )));
    key_row.set_title(&tr("SteamGridDB API key"));
    key_row.set_subtitle(&if has_key {
        tr("Configured")
    } else {
        tr("Not configured")
    });
    setup.set_label(&if has_key { tr("Change") } else { tr("Set up") });

    setup.connect_clicked({
        let dialog = dialog.clone();
        let refs = refs.clone();
        move |_| {
            dialog.close();
            setup_dialog::open_setup_dialog(&refs);
        }
    });

    dialog.present(Some(&refs.window));
}
