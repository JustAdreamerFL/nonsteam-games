use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{live_artwork, paths, sgdb};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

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
    let live_expander: adw::ExpanderRow = builder.object("live_expander").expect("live expander");
    let live_row: adw::SwitchRow = builder.object("live_row").expect("live row");
    let live_status: adw::ActionRow = builder.object("live_status").expect("live status");
    let restart_row: adw::ActionRow = builder.object("restart_row").expect("restart row");
    let restart_button: gtk::Button = builder.object("restart_button").expect("restart button");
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
        "Optional. Apply artwork without restarting Steam.",
    )));
    live_row.set_title(&tr("Enable live artwork"));
    live_row.set_subtitle(&tr("Steam must be restarted after changing this."));
    live_status.set_title(&tr("Status"));

    live_expander.set_title(&tr("Use CEF live apply"));
    live_expander.set_subtitle(&tr("Expand to read the security warnings before enabling."));
    // The warnings only take space while the row is open, so let the sheet
    // follow that instead of keeping one height for both states.
    live_expander.connect_expanded_notify({
        let dialog = dialog.clone();
        move |_| ui_common::fit_dialog_to_content_later(dialog.upcast_ref())
    });
    restart_row.set_title(&tr("Restart Steam"));
    restart_row.set_subtitle(&tr(
        "Closes running games. Use this after changing the setting above.",
    ));
    restart_button.set_label(&tr("Restart Steam"));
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
    live_expander.set_expanded(enabled);
    update_live_status(&live_status, &restart_row, enabled);

    let updating = Rc::new(Cell::new(false));
    let updating_for_signal = updating.clone();
    let dialog_for_signal = dialog.clone();
    let refs_for_signal = refs.clone();
    let live_status_for_signal = live_status.clone();
    let restart_row_for_signal = restart_row.clone();
    live_row.connect_active_notify(move |row| {
        if updating_for_signal.get() {
            return;
        }
        let desired = row.is_active();
        if desired == live_artwork::enabled() {
            update_live_status(&live_status_for_signal, &restart_row_for_signal, desired);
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
                    update_live_status(&live_status_for_signal, &restart_row_for_signal, false);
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
        let restart_row = restart_row_for_signal.clone();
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
                    update_live_status(&live_status, &restart_row, true);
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
        crate::track_dialog(alert.upcast_ref());
        alert.present(Some(&dialog));
    });

    restart_button.connect_clicked({
        let refs = refs.clone();
        let restart_button = restart_button.clone();
        let live_status = live_status.clone();
        let restart_row = restart_row.clone();
        let dialog = dialog.clone();
        move |_| {
            let alert = adw::AlertDialog::builder()
                .heading(tr("Restart Steam?"))
                .body(tr(
                    "Steam will close running games and start again. Use this only when no game is running.",
                ))
                .build();
            alert.add_response("cancel", &tr("Cancel"));
            alert.add_response("restart", &tr("Restart"));
            alert.set_response_appearance("restart", adw::ResponseAppearance::Suggested);
            alert.set_default_response(Some("cancel"));
            alert.set_close_response("cancel");

            let refs = refs.clone();
            let restart_button = restart_button.clone();
            let live_status = live_status.clone();
            let restart_row = restart_row.clone();
            alert.connect_response(None, move |_, response| {
                if response != "restart" {
                    return;
                }
                restart_button.set_sensitive(false);
                let refs = refs.clone();
                let restart_button = restart_button.clone();
                let live_status = live_status.clone();
                let restart_row = restart_row.clone();
                ui_common::run_async(
                    live_artwork::restart_steam,
                    move |result| {
                        match result {
                            Ok(()) => {
                                ui_common::toast(&refs.toast, &tr("Steam is restarting"));
                                glib::timeout_add_seconds_local_once(5, move || {
                                    update_live_status(
                                        &live_status,
                                        &restart_row,
                                        live_artwork::enabled(),
                                    );
                                    restart_button.set_sensitive(true);
                                });
                            }
                            Err(error) => {
                                ui_common::toast(&refs.toast, &error.to_string());
                                restart_button.set_sensitive(true);
                            }
                        }
                    },
                );
            });
            crate::track_dialog(alert.upcast_ref());
            alert.present(Some(&dialog));
        }
    });

    setup.connect_clicked({
        let dialog = dialog.clone();
        let refs = refs.clone();
        move |_| {
            dialog.close();
            setup_dialog::open_setup_dialog(&refs);
        }
    });

    crate::track_dialog(dialog.upcast_ref());
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_EXPAND_LIVE").is_some() {
        let live_expander = live_expander.clone();
        glib::timeout_add_seconds_local_once(3, move || {
            live_expander.set_expanded(true);
        });
    }

    dialog.present(Some(&refs.window));
}

fn set_switch(row: &adw::SwitchRow, updating: &Rc<Cell<bool>>, active: bool) {
    updating.set(true);
    row.set_active(active);
    updating.set(false);
}

fn update_live_status(row: &adw::ActionRow, restart_row: &adw::ActionRow, enabled: bool) {
    if !enabled {
        row.set_visible(false);
        restart_row.set_visible(false);
        return;
    }
    row.set_visible(true);
    if live_artwork::probe() {
        row.set_subtitle(&tr(
            "Enabled. The debug port is active; artwork changes apply live.",
        ));
        restart_row.set_visible(false);
    } else if paths::steam_running() {
        row.set_subtitle(&tr(
            "Steam is running, but the debug port is not available. Restart Steam to activate it.",
        ));
        restart_row.set_visible(true);
    } else {
        row.set_subtitle(&tr("Enabled. Start Steam to activate the debug port."));
        restart_row.set_visible(false);
    }
    let row = row.clone();
    glib::timeout_add_local_once(Duration::from_millis(200), move || {
        scroll_to_bottom(row.upcast_ref());
    });
}

fn scroll_to_bottom(widget: &gtk::Widget) {
    let mut current = widget.parent();
    while let Some(parent) = current {
        if let Some(scroller) = parent.downcast_ref::<gtk::ScrolledWindow>() {
            let adjustment = scroller.vadjustment();
            adjustment.set_value(adjustment.upper() - adjustment.page_size());
            return;
        }
        current = parent.parent();
    }
}
