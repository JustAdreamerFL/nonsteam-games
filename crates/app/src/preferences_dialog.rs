use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{live_artwork, paths, sgdb};
use std::cell::Cell;
use std::rc::Rc;

use crate::i18n::tr;
use crate::setup_dialog;
use crate::{UiRefs, ui_builder, ui_common};

pub fn open_preferences_dialog(refs: &Rc<UiRefs>) {
    let builder = ui_builder("preferences");
    let dialog: adw::PreferencesDialog = builder
        .object("preferences_dialog")
        .expect("preferences dialog");
    let group: adw::PreferencesGroup = builder.object("sgdb_group").expect("sgdb group");
    let key_row: adw::ActionRow = builder.object("key_row").expect("key row");
    let setup: gtk::Button = builder.object("setup_button").expect("setup button");
    let live_group: adw::PreferencesGroup = builder.object("live_group").expect("live group");
    let live_row: adw::SwitchRow = builder.object("live_row").expect("live row");
    let live_status: adw::ActionRow = builder.object("live_status").expect("live status");
    let warning_group: adw::PreferencesGroup =
        builder.object("warning_group").expect("warning group");
    let warning_local: adw::ActionRow = builder.object("warning_local").expect("warning local");
    let warning_restart: adw::ActionRow =
        builder.object("warning_restart").expect("warning restart");
    let warning_unofficial: adw::ActionRow = builder
        .object("warning_unofficial")
        .expect("warning unofficial");
    let warning_shared: adw::ActionRow = builder.object("warning_shared").expect("warning shared");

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

    live_group.set_title(&tr("Live artwork"));
    live_group.set_description(Some(&tr(
        "Apply artwork without restarting Steam. This uses Steam's internal CEF debugging port.",
    )));
    live_row.set_title(&tr("Use CEF live apply"));
    live_row.set_subtitle(&tr(
        "Off by default. Steam must be restarted after changing this.",
    ));
    live_status.set_title(&tr("Status"));

    warning_group.set_title(&tr("Read before enabling"));
    warning_local.set_title(&tr("Local process access"));
    warning_local.set_subtitle(&tr(
        "While enabled, another program running as you can control Steam and read your session.",
    ));
    warning_restart.set_title(&tr("Restart required"));
    warning_restart.set_subtitle(&tr(
        "Steam must be restarted after enabling or disabling this option.",
    ));
    warning_unofficial.set_title(&tr("Not an official API"));
    warning_unofficial.set_subtitle(&tr(
        "Valve can change this internal interface. If live apply fails, artwork will appear after the next Steam restart.",
    ));
    warning_shared.set_title(&tr("Shared computers"));
    warning_shared.set_subtitle(&tr(
        "Leave this off on a shared PC or Steam Deck. Anyone who can reach the debug port can drive Steam.",
    ));

    let enabled = live_artwork::enabled();
    live_row.set_active(enabled);
    update_live_status(&live_status, enabled);

    let updating = Rc::new(Cell::new(false));
    let updating_for_signal = updating.clone();
    let dialog_for_signal = dialog.clone();
    let refs_for_signal = refs.clone();
    let live_status_for_signal = live_status.clone();
    live_row.connect_active_notify(move |row| {
        if updating_for_signal.get() {
            return;
        }
        let desired = row.is_active();
        if desired == live_artwork::enabled() {
            update_live_status(&live_status_for_signal, desired);
            return;
        }
        if !desired {
            let Some(root) = paths::steam_root() else {
                ui_common::toast(
                    &refs_for_signal.toast,
                    &tr("Steam installation not found"),
                );
                set_switch(row, &updating_for_signal, false);
                return;
            };
            match live_artwork::set_enabled(&root, false) {
                Ok(()) => {
                    update_live_status(&live_status_for_signal, false);
                    ui_common::toast(
                        &refs_for_signal.toast,
                        &tr("Live artwork disabled. Restart Steam to close the debug port."),
                    );
                }
                Err(error) => {
                    ui_common::toast(&refs_for_signal.toast, &error.to_string());
                    set_switch(row, &updating_for_signal, true);
                }
            }
            return;
        }

        let alert = adw::AlertDialog::builder()
            .heading(tr("Enable Steam's debug port?"))
            .body(tr(
                "nonsteam games will ask Steam to open its internal CEF debugging port so artwork changes can apply without a restart.\n\nWhile it is on, any program running as your user can control Steam, change settings, or show fake dialogs. Enable it only on a computer you trust, and leave it off on shared PCs and Steam Decks.\n\nSteam must be restarted after this change.",
            ))
            .build();
        alert.add_response("cancel", &tr("Cancel"));
        alert.add_response("enable", &tr("Enable"));
        alert.set_response_appearance("enable", adw::ResponseAppearance::Suggested);
        alert.set_default_response(Some("cancel"));
        alert.set_close_response("cancel");

        let updating = updating_for_signal.clone();
        let row = row.clone();
        let refs = refs_for_signal.clone();
        let live_status = live_status_for_signal.clone();
        let dialog = dialog_for_signal.clone();
        alert.connect_response(None, move |_, response| {
            if response != "enable" {
                set_switch(&row, &updating, false);
                return;
            }
            let Some(root) = paths::steam_root() else {
                ui_common::toast(&refs.toast, &tr("Steam installation not found"));
                set_switch(&row, &updating, false);
                return;
            };
            match live_artwork::set_enabled(&root, true) {
                Ok(()) => {
                    update_live_status(&live_status, true);
                    ui_common::toast(
                        &refs.toast,
                        &tr("Live artwork enabled. Restart Steam to activate the debug port."),
                    );
                }
                Err(error) => {
                    ui_common::toast(&refs.toast, &error.to_string());
                    set_switch(&row, &updating, false);
                }
            }
        });
        alert.present(Some(&dialog));
    });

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

fn set_switch(row: &adw::SwitchRow, updating: &Rc<Cell<bool>>, active: bool) {
    updating.set(true);
    row.set_active(active);
    updating.set(false);
}

fn update_live_status(row: &adw::ActionRow, enabled: bool) {
    let text = if !enabled {
        if live_artwork::port_listening() {
            tr(
                "Off in the app, but Steam still has the debug port open. Restart Steam to close it.",
            )
        } else {
            tr("Off. Artwork changes are applied after a Steam restart.")
        }
    } else if live_artwork::port_listening() {
        tr("Enabled. The debug port is active; artwork changes apply live.")
    } else {
        tr("Enabled, but the debug port is not reachable. Restart Steam to activate it.")
    };
    row.set_subtitle(&text);
}
