use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{paths, scan, steam};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use crate::i18n::{tr, tr_args};
use crate::{UiRefs, library, ui_builder, ui_common};

/// Widgets of the import sheet, kept together so the scan and import callbacks
/// can reach them without capturing a dozen locals each.
struct ImportUi {
    dialog: adw::Dialog,
    toast: adw::ToastOverlay,
    status_row: adw::ActionRow,
    spinner: gtk::Spinner,
    progress_row: adw::PreferencesRow,
    progress_group: adw::PreferencesGroup,
    bar: gtk::ProgressBar,
    results_group: adw::PreferencesGroup,
    select_all_row: adw::ActionRow,
    select_all: gtk::CheckButton,
    summary_group: adw::PreferencesGroup,
    cancel_button: gtk::Button,
    rescan_button: gtk::Button,
    import_button: gtk::Button,
}

/// One found game with its row and check button, so a rescan can clear the
/// list and the import reads exactly what the user sees.
type GameRow = (scan::FoundGame, adw::ActionRow, gtk::CheckButton);

struct ImportState {
    rows: RefCell<Vec<GameRow>>,
    cancel: RefCell<Arc<AtomicBool>>,
    /// Bumped on every scan so a stale poll loop stops on its own.
    scan_token: Cell<u64>,
    importing: Cell<bool>,
    /// Guards the select-all <-> row check loop.
    updating_checks: Cell<bool>,
}

enum ScanMsg {
    Progress(scan::ScanProgress),
    Done(Box<scan::ScanOutcome>),
}

struct ChannelObserver {
    sender: mpsc::Sender<ScanMsg>,
}

impl scan::ScanObserver for ChannelObserver {
    fn progress(&self, progress: &scan::ScanProgress) {
        let _ = self.sender.send(ScanMsg::Progress(progress.clone()));
    }
}

pub fn open_import_dialog(refs: &Rc<UiRefs>) {
    let builder = ui_builder("import");
    let dialog: adw::Dialog = builder.object("import_dialog").expect("import dialog");
    let ui = Rc::new(ImportUi {
        dialog: dialog.clone(),
        toast: builder.object("import_toast").expect("import toast"),
        status_row: builder.object("status_row").expect("status row"),
        spinner: builder.object("scan_spinner").expect("scan spinner"),
        progress_row: builder.object("progress_row").expect("progress row"),
        progress_group: builder.object("progress_group").expect("progress group"),
        bar: builder.object("import_bar").expect("import bar"),
        results_group: builder.object("results_group").expect("results group"),
        select_all_row: builder.object("select_all_row").expect("select all row"),
        select_all: builder
            .object("select_all_check")
            .expect("select all check"),
        summary_group: builder.object("summary_group").expect("summary group"),
        cancel_button: builder.object("cancel_button").expect("cancel button"),
        rescan_button: builder.object("rescan_button").expect("rescan button"),
        import_button: builder.object("import_button").expect("import button"),
    });
    let state = Rc::new(ImportState {
        rows: RefCell::new(Vec::new()),
        cancel: RefCell::new(Arc::new(AtomicBool::new(false))),
        scan_token: Cell::new(0),
        importing: Cell::new(false),
        updating_checks: Cell::new(false),
    });

    ui.cancel_button.set_label(&tr("Cancel"));
    ui.rescan_button.set_label(&tr("Scan again"));
    ui.select_all_row.set_title(&tr("Select all"));
    ui.results_group.set_title(&tr("Found games"));
    ui.progress_group.set_title(&tr("Scan"));
    ui.progress_group.set_description(Some(&tr(
        "Searches this computer for games installed outside Steam. Epic, GOG, EA, Ubisoft, Battle.net, Xbox, Heroic and Lutris games are kept, Steam games are skipped.",
    )));
    dialog.set_title(&tr("Import games from disk"));

    ui.cancel_button.connect_clicked({
        let state = state.clone();
        move |_| state.cancel.borrow().store(true, Ordering::Relaxed)
    });
    ui.rescan_button.connect_clicked({
        let ui = ui.clone();
        let refs = refs.clone();
        let state = state.clone();
        move |_| start_scan(&ui, &refs, &state)
    });
    ui.import_button.connect_clicked({
        let ui = ui.clone();
        let refs = refs.clone();
        let state = state.clone();
        move |_| import_selected(&ui, &refs, &state)
    });
    ui.select_all.connect_toggled({
        let ui = ui.clone();
        let state = state.clone();
        move |check| {
            if state.updating_checks.get() {
                return;
            }
            state.updating_checks.set(true);
            let active = check.is_active();
            for (_, _, row_check) in state.rows.borrow().iter() {
                row_check.set_active(active);
            }
            state.updating_checks.set(false);
            update_import_button(&ui, &state);
        }
    });
    ui.select_all_row.connect_activated({
        let check = ui.select_all.clone();
        move |_| check.set_active(!check.is_active())
    });
    dialog.connect_closed({
        let state = state.clone();
        move |_| state.cancel.borrow().store(true, Ordering::Relaxed)
    });

    crate::present_dialog("import", &dialog, &refs.window);
    start_scan(&ui, refs, &state);
}

fn start_scan(ui: &Rc<ImportUi>, refs: &Rc<UiRefs>, state: &Rc<ImportState>) {
    if state.importing.get() {
        return;
    }
    let token = state.scan_token.get() + 1;
    state.scan_token.set(token);
    let cancel = Arc::new(AtomicBool::new(false));
    *state.cancel.borrow_mut() = cancel.clone();
    for (_, row, _) in state.rows.borrow_mut().drain(..) {
        row.unparent();
    }
    ui.results_group.set_visible(false);
    ui.summary_group.set_visible(false);
    ui.select_all.set_active(true);
    ui.progress_row.set_visible(true);
    ui.bar.set_fraction(0.0);
    ui.bar.set_text(None);
    ui.spinner.set_visible(true);
    ui.spinner.start();
    ui.status_row.set_title(&tr("Scanning this computer…"));
    ui.status_row.set_subtitle("");
    ui.cancel_button.set_visible(true);
    ui.rescan_button.set_visible(false);
    ui.import_button.set_sensitive(false);
    ui.import_button.set_label(&tr("Import"));

    let (sender, receiver) = mpsc::channel::<ScanMsg>();
    let roots: Vec<PathBuf> = std::env::var_os("NONSTEAM_TEST_IMPORT_ROOT")
        .map(|value| vec![PathBuf::from(value)])
        .unwrap_or_default();
    let thread_cancel = cancel.clone();
    thread::spawn(move || {
        let observer = ChannelObserver {
            sender: sender.clone(),
        };
        let options = scan::ScanOptions {
            roots,
            threads: 0,
            min_score: 6.0,
            cancel: thread_cancel,
        };
        let outcome = scan::scan_games(&options, &observer);
        let _ = sender.send(ScanMsg::Done(Box::new(outcome)));
    });

    let closed = Rc::new(Cell::new(false));
    ui.dialog.connect_closed({
        let closed = closed.clone();
        move |_| closed.set(true)
    });
    let ui_poll = ui.clone();
    let refs_poll = refs.clone();
    let state_poll = state.clone();
    glib::timeout_add_local(Duration::from_millis(100), move || {
        if closed.get() || state_poll.scan_token.get() != token {
            return glib::ControlFlow::Break;
        }
        loop {
            match receiver.try_recv() {
                Ok(ScanMsg::Progress(progress)) => apply_progress(&ui_poll, &progress),
                Ok(ScanMsg::Done(outcome)) => {
                    finish_scan(&ui_poll, &refs_poll, &state_poll, *outcome);
                    return glib::ControlFlow::Break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return glib::ControlFlow::Break,
            }
        }
        glib::ControlFlow::Continue
    });
}

fn apply_progress(ui: &ImportUi, progress: &scan::ScanProgress) {
    match progress.stage {
        scan::ScanStage::Walking => {
            ui.bar.pulse();
            ui.bar.set_text(Some(&tr("Scanning…")));
            ui.status_row.set_title(&tr("Scanning this computer…"));
            ui.status_row.set_subtitle(&tr_args(
                "{dirs} folders, {files} files, {exes} executables",
                &[
                    ("dirs", &progress.dirs.to_string()),
                    ("files", &progress.files.to_string()),
                    ("exes", &progress.exes.to_string()),
                ],
            ));
        }
        scan::ScanStage::Filtering => {
            let fraction = if progress.total == 0 {
                0.0
            } else {
                progress.checked as f64 / progress.total as f64
            };
            ui.bar.set_fraction(fraction);
            ui.bar.set_text(Some(&tr_args(
                "{checked} / {total} executables",
                &[
                    ("checked", &progress.checked.to_string()),
                    ("total", &progress.total.to_string()),
                ],
            )));
            ui.status_row.set_title(&tr("Checking executables…"));
            ui.status_row.set_subtitle(&tr_args(
                "{found} game candidates so far",
                &[("found", &progress.found.to_string())],
            ));
        }
        scan::ScanStage::Done => {}
    }
}

fn finish_scan(
    ui: &Rc<ImportUi>,
    refs: &Rc<UiRefs>,
    state: &Rc<ImportState>,
    outcome: scan::ScanOutcome,
) {
    ui.spinner.stop();
    ui.spinner.set_visible(false);
    ui.cancel_button.set_visible(false);
    ui.rescan_button.set_visible(true);
    if outcome.cancelled {
        ui.bar.set_fraction(0.0);
        ui.bar.set_text(Some(&tr("Cancelled")));
        ui.status_row.set_title(&tr("Scan cancelled."));
        ui.status_row.set_subtitle("");
        return;
    }
    ui.bar.set_fraction(1.0);
    ui.bar.set_text(Some(&tr("Done")));
    let seconds = outcome.stats.walk_seconds + outcome.stats.filter_seconds;
    ui.status_row.set_subtitle(&tr_args(
        "{exes} executables checked in {seconds} s",
        &[
            ("exes", &outcome.stats.total_exes.to_string()),
            ("seconds", &format!("{seconds:.1}")),
        ],
    ));
    if outcome.games.is_empty() {
        ui.status_row.set_title(&tr("No games found."));
        return;
    }
    ui.status_row.set_title(&tr_args(
        "{count} games found",
        &[("count", &outcome.games.len().to_string())],
    ));
    ui.results_group.set_visible(true);
    for game in &outcome.games {
        let row = adw::ActionRow::builder()
            .title(&game.name)
            .subtitle(game.exe.to_string_lossy().into_owned())
            .activatable(true)
            .build();
        let check = gtk::CheckButton::new();
        check.set_active(true);
        check.set_valign(gtk::Align::Center);
        row.add_suffix(&check);
        row.connect_activated({
            let check = check.clone();
            move |_| check.set_active(!check.is_active())
        });
        check.connect_toggled({
            let ui = ui.clone();
            let state = state.clone();
            move |_| {
                if state.updating_checks.get() {
                    return;
                }
                update_import_button(&ui, &state);
            }
        });
        ui.results_group.add(&row);
        state.rows.borrow_mut().push((game.clone(), row, check));
    }
    update_import_button(ui, state);
    #[cfg(debug_assertions)]
    if std::env::var("NONSTEAM_TEST_IMPORT_AUTO").is_ok_and(|value| value != "0") {
        let ui = ui.clone();
        let refs = refs.clone();
        let state = state.clone();
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            import_selected(&ui, &refs, &state)
        });
    }
    let _ = refs;
}

fn update_import_button(ui: &ImportUi, state: &ImportState) {
    let selected = state
        .rows
        .borrow()
        .iter()
        .filter(|(_, _, check)| check.is_active())
        .count();
    ui.import_button
        .set_sensitive(selected > 0 && !state.importing.get());
    if selected == 0 {
        ui.import_button.set_label(&tr("Import"));
    } else {
        ui.import_button.set_label(&tr_args(
            "Import selected games ({count})",
            &[("count", &selected.to_string())],
        ));
    }
}

fn import_selected(ui: &Rc<ImportUi>, refs: &Rc<UiRefs>, state: &Rc<ImportState>) {
    if state.importing.get() {
        return;
    }
    let selected: Vec<(String, String)> = state
        .rows
        .borrow()
        .iter()
        .filter(|(_, _, check)| check.is_active())
        .map(|(game, _, _)| (game.name.clone(), game.exe.to_string_lossy().into_owned()))
        .collect();
    if selected.is_empty() {
        return;
    }
    if paths::steam_running() {
        ui_common::toast(&ui.toast, &tr("Steam is running. Close it first."));
        return;
    }
    state.importing.set(true);
    ui.import_button.set_sensitive(false);
    ui.rescan_button.set_sensitive(false);
    ui.select_all_row.set_sensitive(false);
    ui.bar.set_fraction(0.0);
    ui.bar.pulse();
    ui.status_row.set_title(&tr_args(
        "Importing {count} games into Steam…",
        &[("count", &selected.len().to_string())],
    ));
    ui.status_row.set_subtitle("");
    let refs_done = refs.clone();
    let ui_done = ui.clone();
    let state_done = state.clone();
    ui_common::run_async(
        move || -> Result<steam::ImportResult, String> {
            let root = paths::steam_root().ok_or_else(|| tr("Steam installation not found"))?;
            let user = paths::active_user(&root, None);
            let games: Vec<steam::ImportGame> = selected
                .into_iter()
                .map(|(name, exe)| steam::ImportGame { name, exe })
                .collect();
            steam::import_games(&root, user.as_deref(), &games)
                .map_err(|error| format!("{error:#}"))
        },
        move |result| {
            state_done.importing.set(false);
            ui_done.rescan_button.set_sensitive(true);
            ui_done.select_all_row.set_sensitive(true);
            match result {
                Ok(result) => {
                    let added = result.added.len();
                    let skipped = result.skipped.len();
                    let text = match (added, skipped) {
                        (0, skipped) => tr_args(
                            "All selected games are already in Steam ({count}).",
                            &[("count", &skipped.to_string())],
                        ),
                        (added, 0) => tr_args(
                            "Imported games: {count}. Start Steam to see them.",
                            &[("count", &added.to_string())],
                        ),
                        (added, skipped) => tr_args(
                            "Imported games: {count}, already in Steam: {skipped}.",
                            &[
                                ("count", &added.to_string()),
                                ("skipped", &skipped.to_string()),
                            ],
                        ),
                    };
                    ui_done.bar.set_fraction(1.0);
                    ui_done.bar.set_text(Some(&tr("Done")));
                    ui_done.status_row.set_title(&text);
                    ui_done
                        .status_row
                        .set_subtitle(&result.shortcuts_path.to_string_lossy());
                    ui_common::toast(&ui_done.toast, &text);
                    library::refresh(&refs_done);
                }
                Err(error) => {
                    ui_done.bar.set_fraction(0.0);
                    ui_done.bar.set_text(Some(&tr("Import failed")));
                    ui_done.status_row.set_title(&tr("Import failed."));
                    ui_done.status_row.set_subtitle(&error);
                    ui_common::toast(&ui_done.toast, &error);
                }
            }
            update_import_button(&ui_done, &state_done);
        },
    );
}
