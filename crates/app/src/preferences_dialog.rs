use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::update_prefs::UpdateSettings;
use nonsteam_core::{live_artwork, paths, sgdb};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;

use crate::i18n::{tr, tr_args};
use crate::live_status::{self, StatusRow};
use crate::setup_dialog;
use crate::update;
use crate::{UiRefs, ui_builder, ui_common};

pub fn open_preferences_dialog(refs: &Rc<UiRefs>, check_now: bool) {
    open_preferences_dialog_with(refs, check_now, false);
}

/// Open Preferences from a toast action and reveal the live artwork switch.
pub fn open_preferences_dialog_focus_live(refs: &Rc<UiRefs>) {
    open_preferences_dialog_with(refs, false, true);
}

fn open_preferences_dialog_with(refs: &Rc<UiRefs>, check_now: bool, focus_live: bool) {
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
    let status_icon: gtk::Image = builder.object("cef_status_icon").expect("status icon");
    let fix_button: gtk::Button = builder.object("cef_fix_button").expect("fix button");
    let warning_local: adw::ActionRow = builder.object("warning_local").expect("warning local");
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
    let download_row: adw::PreferencesRow = builder.object("download_row").expect("download row");
    let download_bar: gtk::ProgressBar = builder.object("download_bar").expect("download bar");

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
        download_row,
        download_bar,
        downloading: Cell::new(false),
        availability: update::availability(),
    });
    bind_updates(&updates, refs, check_now);

    live_group.set_title(&tr("Live artwork"));
    live_group.set_description(Some(&tr(
        "Optional. Apply artwork without restarting Steam.",
    )));
    live_row.set_title(&tr("Enable live artwork"));
    // The warnings only take space while the row is open, so let the sheet
    // follow that instead of keeping one height for both states.
    live_expander.connect_expanded_notify({
        let dialog = dialog.clone();
        let live_row = live_row.clone();
        move |expander| {
            ui_common::fit_dialog_to_content_later(dialog.upcast_ref());
            if expander.is_expanded() {
                let row = live_row.downgrade();
                expander.add_tick_callback(move |expander, _| {
                    use gtk::glib::ControlFlow::{Break, Continue};
                    let Some(row) = row.upgrade() else {
                        return Break;
                    };
                    if !expander.is_expanded() || !expander.is_mapped() {
                        return Break;
                    }
                    if !row.is_mapped() || row.height() <= 1 {
                        return Continue;
                    }
                    // The switch is first. Focus as soon as its own row is
                    // exposed, not after the warning rows finish opening.
                    if let Some(revealer) = row.ancestor(gtk::Revealer::static_type())
                        && !row.compute_bounds(&revealer).is_some_and(|bounds| {
                            bounds.y() >= -1.0
                                && bounds.y() + bounds.height() <= revealer.height() as f32 + 1.0
                        })
                    {
                        return Continue;
                    }
                    if row.grab_focus() {
                        crate::flow_keys::trace("live artwork switch focused");
                        Break
                    } else {
                        Continue
                    }
                });
            }
        }
    });
    warning_local.set_title(&tr("Local process access"));
    warning_local.set_subtitle(&tr(
        "While enabled, another program running as you can control Steam and read your session.",
    ));
    warning_unofficial.set_title(&tr("Not an official API"));
    warning_unofficial.set_subtitle(&tr(
        "Valve can change this internal interface. If live apply fails, artwork will appear after the next Steam restart.",
    ));
    warning_shared.set_title(&tr("Shared computers"));
    warning_shared.set_subtitle(&tr(
        "Leave this off on a shared PC or Steam Deck. Anyone who can reach the debug port can drive Steam.",
    ));

    let status = StatusRow::new(live_expander.clone(), status_icon, fix_button.clone());
    // Pre-fill the full Off text before the sheet is measured: the blueprint
    // placeholder subtitle is one line shorter, so leaving it made the sheet
    // grow a text line right after opening.
    status.set_state(live_status::CefState::Off);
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
    // The warnings row starts collapsed every time: an enabled live artwork
    // only shows up in the status row above, never as an opened expander.
    live_expander.set_expanded(false);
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
                crate::toast_in_context(
                    &refs_for_signal,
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
                    crate::toast_in_context(
                        &refs_for_signal,
                        &tr("Live artwork disabled."),
                    );
                }
                Err(error) => {
                    crate::toast_in_context(&refs_for_signal, &error.to_string());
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
                "Any program running as you can control Steam while the debug port is on.\n\nAre you sure?",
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
                crate::toast_in_context(&refs, &tr("Steam installation not found"));
                set_switch(&row, &updating, false);
                return;
            };
            match live_artwork::set_enabled(&root, true) {
                Ok(()) => {
                    refresh_status(&refs, &status, dialog_for_refresh.clone());
                    crate::toast_in_context(
                        &refs,
                        &tr("Live artwork enabled."),
                    );
                }
                Err(error) => {
                    crate::toast_in_context(&refs, &error.to_string());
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
            let toast_dialog = dialog.clone();
            setup_dialog::open_setup_dialog(
                &refs,
                &dialog,
                move || {
                    let has_key = sgdb::has_key();
                    key_row.set_subtitle(&if has_key {
                        tr("Configured")
                    } else {
                        tr("Not configured")
                    });
                    setup.set_label(&if has_key { tr("Change") } else { tr("Set up") });
                },
                move || {
                    toast_dialog.add_toast(ui_common::new_toast(&tr("SteamGridDB API key saved")));
                },
            );
        }
    });

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_EXPAND_LIVE").is_some() {
        let live_expander = live_expander.clone();
        gtk::glib::timeout_add_seconds_local_once(3, move || {
            live_expander.set_expanded(true);
        });
    }

    let refs_closed = refs.clone();
    dialog.connect_closed(move |_| live_status::refresh_banner(&refs_closed));
    install_escape_close(&dialog);
    crate::present_dialog("preferences", dialog.upcast_ref(), &refs.window);
    // The status row and the expander can change height after the sheet is
    // shown, so keep fitting while the content settles. Without this the sheet
    // opens at its pre-settle height and the last row needs a scroll.
    ui_common::fit_dialog_to_content_later(dialog.upcast_ref());
    if focus_live {
        let live_expander = live_expander.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || {
            live_expander.set_expanded(true);
        });
    }
}

/// Escape closes Preferences from anywhere while it is open. libadwaita's
/// own Escape shortcut lives on the dialog's managed scope and stops firing
/// when an expanded row's child takes focus away from it.
fn install_escape_close(dialog: &adw::PreferencesDialog) {
    let Some(root) = dialog.child() else {
        return;
    };
    let dialog_weak = dialog.downgrade();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if key == gtk::gdk::Key::Escape
            && !state.intersects(
                gtk::gdk::ModifierType::CONTROL_MASK
                    | gtk::gdk::ModifierType::ALT_MASK
                    | gtk::gdk::ModifierType::META_MASK,
            )
            && let Some(dialog) = dialog_weak.upgrade()
        {
            dialog.close();
            return gtk::glib::Propagation::Stop;
        }
        gtk::glib::Propagation::Proceed
    });
    root.add_controller(keys.clone());
    let root_weak = root.downgrade();
    let keys_cleanup = keys.clone();
    dialog.connect_closed(move |_| {
        if let Some(root) = root_weak.upgrade() {
            root.remove_controller(&keys_cleanup);
        }
    });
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
    download_row: adw::PreferencesRow,
    download_bar: gtk::ProgressBar,
    downloading: Cell<bool>,
    availability: update::Availability,
}

fn bind_updates(ui: &Rc<UpdatesUi>, refs: &Rc<UiRefs>, check_now: bool) {
    match ui.availability.clone() {
        update::Availability::Ready { root, .. } => {
            let settings = UpdateSettings::load();
            // The switch is filled before its handler is attached, so writing
            // the stored value back does not look like a user action.
            ui.auto_row.set_active(settings.auto);
            ui.auto_row.connect_active_notify({
                let refs = refs.clone();
                move |row| {
                    if let Err(error) = update::set_auto(row.is_active()) {
                        crate::toast_in_context(&refs, &error.to_string());
                    }
                }
            });
            ui.update_button.connect_clicked({
                let ui = ui.clone();
                move |_| start_check(&ui)
            });
            ui.install_button.connect_clicked({
                let ui = ui.clone();
                let root = root.clone();
                let refs = refs.clone();
                move |_| {
                    if update::pending_version(&root).is_some() {
                        quit_and_restart(&root, &refs);
                    } else {
                        start_download(&ui, &refs);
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

/// Run the check on a worker thread. The manual check fetches only the
/// manifest, so it answers quickly. Downloading the package waits for the
/// Install button in `start_download`. The result is stored by the updater
/// and read back here, so the row and the file can never disagree.
fn start_check(ui: &Rc<UpdatesUi>) {
    ui.spinner.set_visible(true);
    ui.update_button.set_sensitive(false);
    ui.install_button.set_sensitive(false);
    // The spinner lives inside the expander, so a check has to open it. The
    // expander subtitle keeps its three states and never flickers to a
    // progress sentence while the check runs.
    ui.expander.set_expanded(true);
    ui.update_row.set_subtitle("");
    // Keep focus inside the dialog on a row that stays visible while the
    // buttons are disabled for the check.
    ui.expander.grab_focus();
    ui_common::fit_dialog_to_content_later(ui.dialog.upcast_ref());
    let done = ui.clone();
    ui_common::run_async(update::check_only, move |report| {
        done.spinner.set_visible(false);
        done.update_button.set_sensitive(true);
        done.install_button.set_sensitive(true);
        let _ = &report;
        render_updates(&done);
        if done.install_button.is_visible() && done.install_button.is_sensitive() {
            done.install_button.grab_focus();
        } else if done.update_button.is_visible() && done.update_button.is_sensitive() {
            done.update_button.grab_focus();
        } else {
            done.expander.grab_focus();
        }
        ui_common::fit_dialog_to_content_later(done.dialog.upcast_ref());
    });
}

/// Quit and let the launcher apply the staged update and restart. The flag
/// is written first: if it fails there is nothing to do after the quit.
fn quit_and_restart(root: &std::path::Path, refs: &Rc<UiRefs>) {
    if let Err(error) = update::request_install_and_restart(root) {
        crate::toast_in_context(refs, &error.to_string());
        return;
    }
    #[cfg(target_os = "linux")]
    spawn_linux_restart_helper(root);
    if let Some(app) = refs.window.application() {
        app.quit();
    }
}

/// Older installed launchers apply the staged update after the app exits but
/// do not bring it back (the root launcher is installed by the installer and
/// not replaced by an in-app update). When this process was not started by a
/// looping launcher, leave a detached shell helper that waits for the app and
/// the old launcher to exit, applies any still-pending update, then starts the
/// installed wrapper again. A current launcher sets NONSTEAM_LAUNCHER_LOOPS
/// and handles the restart itself, so the helper is skipped.
#[cfg(target_os = "linux")]
fn spawn_linux_restart_helper(root: &std::path::Path) {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    if std::env::var_os("NONSTEAM_LAUNCHER_LOOPS").is_some() {
        return;
    }
    let pid = std::process::id();
    let ppid = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|stat| {
            let (_, rest) = stat.rsplit_once(')')?;
            rest.split_whitespace().nth(1).map(str::to_string)
        })
        .unwrap_or_else(|| "0".to_string());
    let root_text = root.to_string_lossy();
    let quoted_root = format!("'{}'", root_text.replace('\'', "'\\''"));
    let script = format!(
        "a={pid}; p={ppid}; r={quoted_root}\n\
         while kill -0 $a 2>/dev/null; do sleep 0.2; done\n\
         if [ \"$p\" != 0 ] && [ -r /proc/$p/cmdline ] && grep -qa launcher /proc/$p/cmdline; then\n\
         \ti=0\n\
         \twhile kill -0 $p 2>/dev/null && [ $i -lt 300 ]; do sleep 0.2; i=$((i+1)); done\n\
         fi\n\
         \"$r/updater\" apply --root \"$r\" >/dev/null 2>&1 || true\n\
         rm -f \"$r/state/relaunch-after-update\"\n\
         exec \"$r/nonsteam-games\" >/dev/null 2>&1\n"
    );
    let _ = Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
}

/// Download the offered package in the background behind a slim progress
/// bar under the install button. The check that found the update never
/// downloads anything, so this is where the long wait lives, and it only
/// starts on an explicit press. Progress arrives over a channel and a
/// 100 ms poll paints it. Closing the sheet stops the painting, not the
/// download, which finishes staging on disk for the next visit.
fn start_download(ui: &Rc<UpdatesUi>, refs: &Rc<UiRefs>) {
    if ui.downloading.get() {
        return;
    }
    ui.downloading.set(true);
    ui.spinner.set_visible(false);
    ui.install_button.set_sensitive(false);
    ui.update_button.set_sensitive(false);
    ui.download_bar.set_fraction(0.0);
    ui.download_row.set_visible(true);
    ui.expander.set_expanded(true);
    ui_common::fit_dialog_to_content_later(ui.dialog.upcast_ref());

    let (progress_tx, progress_rx) = mpsc::channel::<(u64, Option<u64>)>();
    let (done_tx, done_rx) = mpsc::channel::<Result<String, String>>();
    thread::spawn(move || {
        let sender = progress_tx;
        let result = update::download_update(move |downloaded, total| {
            let _ = sender.send((downloaded, total));
        });
        let _ = done_tx.send(result);
    });

    let closed = Rc::new(Cell::new(false));
    let closed_flag = closed.clone();
    ui.dialog.connect_closed(move |_| closed_flag.set(true));

    let poll_ui = ui.clone();
    let poll_refs = refs.clone();
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        if closed.get() {
            return gtk::glib::ControlFlow::Break;
        }
        while let Ok((downloaded, total)) = progress_rx.try_recv() {
            match total {
                Some(total) if total > 0 => {
                    poll_ui
                        .download_bar
                        .set_fraction(downloaded as f64 / total as f64);
                }
                _ => poll_ui.download_bar.pulse(),
            }
        }
        match done_rx.try_recv() {
            Ok(Ok(_version)) => {
                poll_ui.downloading.set(false);
                if let update::Availability::Ready { root, .. } = &poll_ui.availability {
                    quit_and_restart(root, &poll_refs);
                }
                gtk::glib::ControlFlow::Break
            }
            Ok(Err(message)) => {
                poll_ui.downloading.set(false);
                poll_ui.download_row.set_visible(false);
                poll_ui.download_bar.set_fraction(0.0);
                poll_ui.install_button.set_sensitive(true);
                poll_ui.update_button.set_sensitive(true);
                let first_line = message.lines().next().unwrap_or("").to_string();
                if !first_line.is_empty() {
                    crate::toast_in_context(&poll_refs, &first_line);
                }
                render_updates(&poll_ui);
                ui_common::fit_dialog_to_content_later(poll_ui.dialog.upcast_ref());
                gtk::glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => {
                poll_ui.downloading.set(false);
                poll_ui.download_row.set_visible(false);
                poll_ui.install_button.set_sensitive(true);
                poll_ui.update_button.set_sensitive(true);
                render_updates(&poll_ui);
                ui_common::fit_dialog_to_content_later(poll_ui.dialog.upcast_ref());
                gtk::glib::ControlFlow::Break
            }
        }
    });
}

fn render_updates(ui: &Rc<UpdatesUi>) {
    let settings = UpdateSettings::load();
    let (pending, current) = match &ui.availability {
        update::Availability::Ready { root, .. } => (
            update::pending_version(root),
            update::current_version(Some(root)),
        ),
        _ => (None, String::new()),
    };
    // One action per row: while an update waits, the check button gives way to
    // the install button instead of sitting next to it. An update counts as
    // waiting whether its package is already staged or only the quick
    // manifest check has found it. The download starts on the install press.
    // The expander carries a short state line, the row with the button only
    // says what the button does.
    let offered = pending
        .clone()
        .or_else(|| update::available_version(&settings, &current));
    ui.update_button.set_visible(offered.is_none());
    ui.install_button.set_visible(offered.is_some());
    // The expander title speaks only the three states the row can be in: an
    // update already downloaded (ready), one offered by the last check
    // (available), or nothing to install (current version). It carries no
    // subtitle, the installed and target versions live on the update row
    // inside the expander only when there is an update.
    let title = if pending.is_some() {
        tr("Update ready")
    } else if offered.is_some() {
        tr("Update available")
    } else {
        tr("You are up to date")
    };
    ui.expander.set_title(&title);
    ui.expander.set_subtitle("");
    if let Some(next) = offered.clone() {
        // The row is named after what it can do right now, so a ready update
        // never sits behind a row that still offers to check.
        ui.update_row.set_title(&tr("Install update"));
        let subtitle = tr_args(
            "Installed version {current}, update {next}",
            &[("current", &current), ("next", &next)],
        );
        ui.update_row.set_subtitle(&subtitle);
        // The button is what the user has to reach, so the row opens itself.
        ui.expander.set_expanded(true);
        return;
    }
    ui.update_row.set_title(&tr("Check for updates"));
    ui.update_row.set_subtitle("");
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
