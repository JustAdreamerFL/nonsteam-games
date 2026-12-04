use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::sgdb;
use std::rc::Rc;

use crate::i18n::tr;
use crate::setup_dialog;
use crate::UiRefs;

pub fn open_preferences_dialog(refs: &Rc<UiRefs>) {
    let dialog = adw::PreferencesDialog::builder()
        .title(tr("Preferences"))
        .build();
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title(tr("SteamGridDB"))
        .description(tr(
            "SteamGridDB provides better artwork for non-Steam shortcuts.",
        ))
        .build();

    let has_key = sgdb::has_key();
    let row = adw::ActionRow::builder()
        .title(tr("SteamGridDB API key"))
        .subtitle(if has_key {
            tr("Configured")
        } else {
            tr("Not configured")
        })
        .build();
    let action = gtk::Button::with_label(&if has_key {
        tr("Change")
    } else {
        tr("Set up")
    });
    action.set_valign(gtk::Align::Center);
    action.connect_clicked({
        let dialog = dialog.clone();
        let refs = refs.clone();
        move |_| {
            dialog.close();
            setup_dialog::open_setup_dialog(&refs);
        }
    });
    row.add_suffix(&action);
    group.add(&row);
    page.add(&group);
    dialog.add(&page);
    dialog.present(Some(&refs.window));
}
