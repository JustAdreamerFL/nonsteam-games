use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::update_prefs::{CheckResult, UpdateSettings};
use nonsteam_core::{live_artwork, paths, sgdb};
use std::cell::Cell;
use std::rc::Rc;

use crate::i18n::{tr, tr_args};
use crate::live_status::{self, StatusRow};
use crate::setup_dialog;
use crate::update;
use crate::{UiRefs, ui_builder, ui_common};

pub fn open_preferences_dialog(refs: &Rc<UiRefs>, check_now: bool) {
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

    let updates_group: adw::PreferencesGroup =
        builder.object("updates_group").expect("updates group");
    let updates_expander: adw::ExpanderRow = builder
        .object("updates_expander")
        .expect("updates expander");
    let auto_row: adw::SwitchRow = builder.object("auto_update_row").expect("auto row");
    let update_row: adw::ActionRow = builder.object("update_row").expect("update row");
    let update_spinner: adw::Spinner = builder.object("update_spinner").expect("update spinner");
    let update_button: gtk::Button = builder.object("update_button").expect("update button");
    let install_button: gtk::Button = builder.object("install_button").expect("install button");
    let managed_row: adw::ActionRow = builder.object("managed_row").expect("managed row");

    updates_group.set_title(&tr("Updates"));
    auto_row.set_title(&tr("Check for updates automatically"));
    auto_row.set_subtitle(&tr("Installs when the app closes."));
    update_row.set_title(&tr("Check for updates"));
    update_button.set_label(&tr("Check now"));
    install_button.set_label(&tr("Install and restart"));
    managed_row.set_title(&tr("This build does not update itself"));

    // The switch lives inside the expander, so an open/close changes the sheet
    // height and has to be followed like the live artwork one.
    updates_expander.connect_expanded_notify({
        let dialog = dialog.clone();
        move |_| ui_common::fit_dialog_to_content_later(dialog.upcast_ref())
    });

    let updates = Rc::new(UpdatesUi {
        dialog: dialog.clone(),
        expander: updates_expander,
        auto_row,
        update_row,
        spinner: update_spinner,
        update_button,
        install_button,
        managed_row,
        availability: update::availability(),
    });
    bind_updates(&updates, refs, check_now);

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
            let dialog_done = dialog.clone();
            live_status::restart_steam(&refs, &dialog, move || {
                refresh_status(&refs_done, &status_done, dialog_done.clone());
            });
        }
    });

    let enabled = live_artwork::enabled();
    live_row.set_active(enabled);
    live_expander.set_expanded(enabled);
    refresh_status(refs, &status, dialog.clone());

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
                    refresh_status(
                        &refs_for_signal,
                        &status_for_signal,
                        dialog_for_signal.clone(),
                    );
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

        // Short on purpose: the full warnings already stand in the expander
        // rows above the switch. This dialog only states the consequence
        // and asks whether the user is sure.
        let alert = adw::AlertDialog::builder()
            .heading(tr("Enable Steam's debug port?"))
            .body(tr(
                "Any program running as you can control Steam while the debug port is on. Steam must restart after this change.\n\nAre you sure?",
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
        let dialog_for_refresh = dialog.clone();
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
                    refresh_status(&refs, &status, dialog_for_refresh.clone());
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

    // The key dialog stacks on top of Preferences instead of replacing it,
    // so closing it lands back here with the row already refreshed.
    setup.connect_clicked({
        let dialog = dialog.clone();
        let refs = refs.clone();
        let key_row = key_row.clone();
        let setup = setup.clone();
        move |_| {
            let key_row = key_row.clone();
            let setup = setup.clone();
            setup_dialog::open_setup_dialog(&refs, &dialog, move || {
                let has_key = sgdb::has_key();
                key_row.set_subtitle(&if has_key {
                    tr("Configured")
                } else {
                    tr("Not configured")
                });
                setup.set_label(&if has_key { tr("Change") } else { tr("Set up") });
            });
        }
    });

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_EXPAND_LIVE").is_some() {
        let live_expander = live_expander.clone();
        gtk::glib::timeout_add_seconds_local_once(3, move || {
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
/// banner. The probe talks HTTP, so it runs on a worker thread. The sheet is
/// refitted when the answer lands: the status text replaces the placeholder
/// from the blueprint, and that text can be a line taller or shorter, so
/// without the refit the sheet keeps the placeholder height and the last row
/// hides behind a scrollbar that a few pixels of height would remove.
fn refresh_status(refs: &Rc<UiRefs>, status: &StatusRow, dialog: adw::PreferencesDialog) {
    let status = status.clone();
    let banner = refs.cef_banner.clone();
    ui_common::run_async(live_status::detect, move |state| {
        status.set_state(state);
        ui_common::fit_dialog_to_content_later(dialog.upcast_ref());
        live_status::apply_banner(&banner, state);
    });
}

/// The Updates group and what this build is allowed to do with it.
struct UpdatesUi {
    dialog: adw::PreferencesDialog,
    expander: adw::ExpanderRow,
    auto_row: adw::SwitchRow,
    update_row: adw::ActionRow,
    spinner: adw::Spinner,
    update_button: gtk::Button,
    install_button: gtk::Button,
    managed_row: adw::ActionRow,
    availability: update::Availability,
}

fn bind_updates(ui: &Rc<UpdatesUi>, refs: &Rc<UiRefs>, check_now: bool) {
    match ui.availability.clone() {
        update::Availability::Ready { root, .. } => {
            let current = update::current_version(Some(&root));
            ui.expander
                .set_title(&tr_args("Version {version}", &[("version", &current)]));
            let settings = UpdateSettings::load();
            // The switch is filled before its handler is attached, so writing
            // the stored value back does not look like a user action.
            ui.auto_row.set_active(settings.auto);
            ui.auto_row.connect_active_notify({
                let refs = refs.clone();
                move |row| {
                    if let Err(error) = update::set_auto(row.is_active()) {
                        ui_common::toast(&refs.toast, &error.to_string());
                    }
                }
            });
            ui.update_button.connect_clicked({
                let ui = ui.clone();
                move |_| start_check(&ui)
            });
            ui.install_button.connect_clicked({
                let root = root.clone();
                let refs = refs.clone();
                move |_| {
                    // The running binary cannot replace its own files, so this
                    // quits and lets the launcher apply and restart. The flag
                    // is written first: if it fails there is nothing to do
                    // after the quit.
                    if let Err(error) = update::request_install_and_restart(&root) {
                        ui_common::toast(&refs.toast, &error.to_string());
                        return;
                    }
                    if let Some(app) = refs.window.application() {
                        app.quit();
                    }
                }
            });
            render_updates(ui);
            if check_now {
                let ui = ui.clone();
                gtk::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(150),
                    move || ui.update_button.emit_clicked(),
                );
            }
        }
        update::Availability::Unsupported(reason) => {
            ui.expander.set_visible(false);
            ui.update_row.set_visible(false);
            ui.managed_row.set_visible(true);
            ui.managed_row.set_subtitle(&unsupported_text(reason));
        }
    }
    ui_common::fit_dialog_to_content_later(ui.dialog.upcast_ref());
}

/// Run the check on a worker thread. The result is stored by the updater and
/// read back here, so the row and the file can never disagree.
fn start_check(ui: &Rc<UpdatesUi>) {
    ui.spinner.set_visible(true);
    ui.update_button.set_sensitive(false);
    ui.install_button.set_sensitive(false);
    // The spinner lives inside the expander, so a check has to open it.
    ui.expander.set_expanded(true);
    ui.expander.set_subtitle(&tr("Checking for updates…"));
    ui.update_row.set_subtitle("");
    ui_common::fit_dialog_to_content_later(ui.dialog.upcast_ref());
    let done = ui.clone();
    ui_common::run_async(update::check_now, move |report| {
        done.spinner.set_visible(false);
        done.update_button.set_sensitive(true);
        done.install_button.set_sensitive(true);
        // The version the updater read from current.txt, not the one this
        // binary was built with.
        done.expander.set_title(&tr_args(
            "Version {version}",
            &[("version", &report.current)],
        ));
        render_updates(&done);
        ui_common::fit_dialog_to_content_later(done.dialog.upcast_ref());
    });
}

fn render_updates(ui: &Rc<UpdatesUi>) {
    let settings = UpdateSettings::load();
    let pending = match &ui.availability {
        update::Availability::Ready { root, .. } => update::pending_version(root),
        _ => None,
    };
    // One action per row: while an update waits, the check button gives way to
    // the install button instead of sitting next to it. The expander carries a
    // short state line, the row with the button only says what the button does.
    ui.update_button.set_visible(pending.is_none());
    ui.install_button.set_visible(pending.is_some());
    if let Some(version) = pending {
        ui.expander.set_subtitle(&tr_args(
            "Version {version} is available",
            &[("version", &version)],
        ));
        // The row is named after what it can do right now, so a ready update
        // never sits behind a row that still offers to check.
        ui.update_row.set_title(&tr("Install update"));
        ui.update_row.set_subtitle("");
        // The button is what the user has to reach, so the row opens itself.
        ui.expander.set_expanded(true);
        return;
    }
    ui.update_row.set_title(&tr("Check for updates"));
    ui.update_row.set_subtitle("");
    let state = match settings.last_result {
        Some(CheckResult::UpToDate) => tr("Current version"),
        Some(CheckResult::Available) => match settings.offered_version.as_deref() {
            Some(version) => tr_args("Version {version} is available", &[("version", version)]),
            None => tr("An update is available"),
        },
        Some(CheckResult::Failed) => settings
            .message
            .clone()
            .unwrap_or_else(|| tr("The last check failed")),
        None => tr("Not checked yet"),
    };
    ui.expander.set_subtitle(&state);
}

fn unsupported_text(reason: update::Unsupported) -> String {
    match reason {
        update::Unsupported::Flatpak => {
            tr("Updates are managed by Flatpak. Use your software center or flatpak update.")
        }
        update::Unsupported::PackageManager => {
            tr("This copy was installed by your package manager. Update it there.")
        }
        update::Unsupported::Portable => {
            tr("Portable builds stay on the version you unpacked. Download a new ZIP to update.")
        }
        update::Unsupported::MissingConfig => {
            tr("The update feed is missing from this installation. Reinstalling restores updates.")
        }
    }
}
