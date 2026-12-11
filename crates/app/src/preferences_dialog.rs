use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{live_artwork, paths, sgdb};
use std::cell::Cell;
use std::rc::Rc;

use crate::i18n::tr;
use crate::live_status::{self, StatusRow};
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
    let status_icon: gtk::Image = builder.object("cef_status_icon").expect("status icon");
    let fix_button: gtk::Button = builder.object("cef_fix_button").expect("fix button");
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

    live_expander.set_title(&tr("Use CEF live apply"));
    live_expander.set_subtitle(&tr("Expand to read the security warnings before enabling."));
    // The warnings only take space while the row is open, so let the sheet
    // follow that instead of keeping one height for both states.
    live_expander.connect_expanded_notify({
        let dialog = dialog.clone();
        move |_| ui_common::fit_dialog_to_content_later(dialog.upcast_ref())
    });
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

    let status = StatusRow::new(live_status, status_icon, fix_button.clone());
    fix_button.connect_clicked({
        let refs = refs.clone();
        let dialog = dialog.clone();
        let status = status.clone();
        move |_| {
            let refs_done = refs.clone();
            let status_done = status.clone();
            live_status::restart_steam(&refs, &dialog, move || {
                refresh_status(&refs_done, &status_done);
            });
        }
    });

    let enabled = live_artwork::enabled();
    live_row.set_active(enabled);
    live_expander.set_expanded(enabled);
    refresh_status(refs, &status);

    let updating = Rc::new(Cell::new(false));
    let updating_for_signal = updating.clone();
    let dialog_for_signal = dialog.clone();
    let refs_for_signal = refs.clone();
    let status_for_signal = status.clone();
    live_row.connect_active_notify(move |row| {
        if updating_for_signal.get() {
            return;
        }
        let desired = row.is_active();
        if desired == live_artwork::enabled() {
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
                    refresh_status(&refs_for_signal, &status_for_signal);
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
        let status = status_for_signal.clone();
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
                    refresh_status(&refs, &status);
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

    setup.connect_clicked({
        let dialog = dialog.clone();
        let refs = refs.clone();
        move |_| {
            dialog.close();
            setup_dialog::open_setup_dialog(&refs);
        }
    });

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_EXPAND_LIVE").is_some() {
        let live_expander = live_expander.clone();
        glib::timeout_add_seconds_local_once(3, move || {
            live_expander.set_expanded(true);
        });
    }

    crate::present_dialog("preferences", dialog.upcast_ref(), &refs.window);
    // The status row and the expander can change height after the sheet is
    // shown, so keep fitting while the content settles. Without this the sheet
    // opens at its pre-settle height and the last row needs a scroll.
    ui_common::fit_dialog_to_content_later(dialog.upcast_ref());
}

fn set_switch(row: &adw::SwitchRow, updating: &Rc<Cell<bool>>, active: bool) {
    updating.set(true);
    row.set_active(active);
    updating.set(false);
}

/// Re-read the CEF state and paint the pill, the tinted row and the library
/// banner. The probe talks HTTP, so it runs on a worker thread.
fn refresh_status(refs: &Rc<UiRefs>, status: &StatusRow) {
    let status = status.clone();
    let banner = refs.cef_banner.clone();
    ui_common::run_async(live_status::detect, move |state| {
        status.set_state(state);
        live_status::apply_banner(&banner, state);
    });
}
