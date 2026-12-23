use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{artwork, live_artwork, paths, scan, steam};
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
    progress_row: adw::PreferencesRow,
    progress_revealer: gtk::Revealer,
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

enum ImportMsg {
    Progress {
        done: usize,
        total: usize,
        name: String,
    },
    Done(Box<Result<ImportSummary, String>>),
}

struct ImportSummary {
    added: usize,
    skipped: usize,
    artwork_failed: usize,
    shortcuts_path: PathBuf,
    /// True when the shortcuts were added through Steam's live API because
    /// Steam was running, instead of being written to shortcuts.vdf.
    live: bool,
}

pub fn open_import_dialog(refs: &Rc<UiRefs>) {
    let builder = ui_builder("import");
    let dialog: adw::Dialog = builder.object("import_dialog").expect("import dialog");
    let ui = Rc::new(ImportUi {
        dialog: dialog.clone(),
        toast: builder.object("import_toast").expect("import toast"),
        status_row: builder.object("status_row").expect("status row"),
        progress_row: builder.object("progress_row").expect("progress row"),
        progress_revealer: builder
            .object("progress_revealer")
            .expect("progress revealer"),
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
    // The status line never wraps: one ellipsized line keeps the row height
    // fixed while scan counters and summaries change.
    ui.status_row.set_subtitle_lines(1);
    ui.results_group.set_title(&tr("Found games"));
    ui.progress_group.set_title(&tr("Scan"));
    ui.progress_group.set_description(Some(&tr(
        "Searches this computer for games installed outside Steam. Only Steam games are skipped.",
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
    // The progress row leaves only after its revealer finished the slide:
    // hiding it on a timer could cut the last frames of the animation and the
    // leftover sliver then vanished in one step. The refit after the hide
    // animates the row's remaining padding away instead of dropping it.
    ui.progress_revealer.connect_child_revealed_notify({
        let row = ui.progress_row.clone();
        let dialog = ui.dialog.clone();
        move |revealer| {
            if revealer.reveals_child() {
                return;
            }
            row.set_visible(false);
            ui_common::fit_dialog_to_content_later(&dialog);
        }
    });
    // Rig hook: the sandbox has no mouse input, so the reported rescan flow
    // (scan again, then scan again) is replayed by pressing the button twice.
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_RESCAN").is_some() {
        let rescan = ui.rescan_button.clone();
        let rescan_again = rescan.clone();
        glib::timeout_add_seconds_local_once(2, move || rescan.emit_clicked());
        glib::timeout_add_seconds_local_once(3, move || rescan_again.emit_clicked());
    }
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
        // Only the group, not the whole ui: a closure that held the ui (which
        // owns the dialog) would keep the closed dialog alive through its own
        // signal handler.
        let results_group = ui.results_group.clone();
        move |_| {
            state.cancel.borrow().store(true, Ordering::Relaxed);
            // Drop the result rows with the sheet: every check button holds
            // the dialog through its toggled handler, so rows left in the
            // group would keep the whole dialog alive.
            let rows: Vec<GameRow> = state.rows.borrow_mut().drain(..).collect();
            for (_, row, _) in rows {
                results_group.remove(&row);
            }
        }
    });

    // The progress row is part of the first layout, not a reveal after the
    // sheet is already on screen: the height pinned before presenting then
    // already includes the bar, and the sheet does not grow while sliding in.
    ui.progress_row.set_visible(true);
    ui.progress_revealer.set_reveal_child(true);
    crate::present_dialog("import", &dialog, &refs.window);
    start_scan(&ui, refs, &state);
}

/// Reveal the progress row. The row is hidden after the slide-in of a
/// previous run, so make it visible first and let the revealer animate from
/// there; the sheet height follows through the dialog fit watcher.
fn show_progress(ui: &ImportUi) {
    ui.progress_row.set_visible(true);
    if !ui.progress_revealer.reveals_child() {
        ui.progress_revealer.set_reveal_child(true);
    }
    ui_common::fit_dialog_to_content_later(ui.dialog.upcast_ref());
}

/// Slide the progress row away. The row itself is hidden by the revealer's
/// child-revealed handler once the slide is over, so a new run that reveals
/// it again simply wins.
fn hide_progress(ui: &ImportUi) {
    ui.progress_revealer.set_reveal_child(false);
    ui_common::fit_dialog_to_content_later(ui.dialog.upcast_ref());
}

fn start_scan(ui: &Rc<ImportUi>, refs: &Rc<UiRefs>, state: &Rc<ImportState>) {
    if state.importing.get() {
        return;
    }
    let token = state.scan_token.get() + 1;
    state.scan_token.set(token);
    // Stop the previous walk, if one is still running: its poll loop is
    // dropped by the token check, but the worker thread would keep walking
    // to the end for nothing.
    state.cancel.borrow().store(true, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    *state.cancel.borrow_mut() = cancel.clone();
    // Keep the previous results on screen, dimmed, while the new scan runs.
    // Clearing the list here shrank the sheet and then grew it back when the
    // scan finished, which read as a bounce, and an empty stretched list is
    // worse than the old one. finish_scan replaces the rows.
    if ui.results_group.is_visible() {
        ui.results_group.set_sensitive(false);
    }
    ui.summary_group.set_visible(false);
    show_progress(ui);
    ui.bar.set_fraction(0.0);
    ui.bar.set_text(None);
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
    // All live detail goes into the progress bar text: it is a single
    // ellipsized line with a fixed height, while a subtitle that grows from
    // "" to the counters changes the row height and makes the sheet re-fit on
    // every tick.
    match progress.stage {
        scan::ScanStage::Walking => {
            ui.bar.pulse();
            ui.bar.set_text(Some(&tr_args(
                "{dirs} folders, {files} files, {exes} executables",
                &[
                    ("dirs", &progress.dirs.to_string()),
                    ("files", &progress.files.to_string()),
                    ("exes", &progress.exes.to_string()),
                ],
            )));
            ui.status_row.set_title(&tr("Scanning this computer…"));
            ui.status_row.set_subtitle("");
        }
        scan::ScanStage::Filtering => {
            let fraction = if progress.total == 0 {
                0.0
            } else {
                progress.checked as f64 / progress.total as f64
            };
            ui.bar.set_fraction(fraction);
            ui.bar.set_text(Some(&tr_args(
                "{checked} / {total} executables, {found} game candidates",
                &[
                    ("checked", &progress.checked.to_string()),
                    ("total", &progress.total.to_string()),
                    ("found", &progress.found.to_string()),
                ],
            )));
            ui.status_row.set_title(&tr("Checking executables…"));
            ui.status_row.set_subtitle("");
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
    ui.cancel_button.set_visible(false);
    ui.rescan_button.set_visible(true);
    ui.results_group.set_sensitive(true);
    if outcome.cancelled {
        ui.status_row.set_title(&tr("Scan cancelled."));
        ui.status_row.set_subtitle("");
        hide_progress(ui);
        update_import_button(ui, state);
        return;
    }
    // Replace the dimmed rows of the previous scan with the fresh ones. The
    // rows leave the vec first so no borrow is held while the group signals
    // run, and they are removed through the group, never unparented: a direct
    // unparent leaves the internal list box with a dangling last row and the
    // next insert trips GTK criticals (and crashes the app).
    let old_rows: Vec<GameRow> = state.rows.borrow_mut().drain(..).collect();
    for (_, row, _) in old_rows {
        ui.results_group.remove(&row);
    }
    ui.select_all.set_active(true);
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
        ui.results_group.set_visible(false);
        hide_progress(ui);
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
    hide_progress(ui);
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
    // While Steam runs the shortcut list can only be changed through Steam
    // itself (live artwork), exactly like the single game Add flow: Steam
    // keeps shortcuts.vdf in memory and rewrites it on exit.
    let steam_running = paths::steam_running();
    if steam_running && !live_artwork::enabled() {
        ui_common::toast(
            &ui.toast,
            &tr("Steam is running. Close it first or enable live artwork in Preferences."),
        );
        return;
    }
    if steam_running && !live_artwork::probe() {
        ui_common::toast(
            &ui.toast,
            &tr("Steam is running without live artwork. Restart Steam once or close it first."),
        );
        return;
    }
    // Past the two checks, a running Steam means the live route.
    let live = steam_running;
    state.importing.set(true);
    ui.import_button.set_sensitive(false);
    ui.rescan_button.set_sensitive(false);
    ui.select_all_row.set_sensitive(false);
    show_progress(ui);
    ui.bar.set_fraction(0.0);
    ui.bar.pulse();
    ui.bar.set_text(Some(&tr("Importing…")));
    ui.status_row.set_title(&tr_args(
        "Importing {count} games into Steam…",
        &[("count", &selected.len().to_string())],
    ));
    ui.status_row.set_subtitle("");

    let (sender, receiver) = mpsc::channel::<ImportMsg>();
    thread::spawn(move || {
        let result = import_games_with_artwork(&selected, &sender, live);
        let _ = sender.send(ImportMsg::Done(Box::new(result)));
    });

    let ui_poll = ui.clone();
    let refs_poll = refs.clone();
    let state_poll = state.clone();
    glib::timeout_add_local(Duration::from_millis(100), move || {
        loop {
            match receiver.try_recv() {
                Ok(ImportMsg::Progress { done, total, name }) => {
                    let fraction = if total == 0 {
                        0.0
                    } else {
                        done as f64 / total as f64
                    };
                    ui_poll.bar.set_fraction(fraction);
                    ui_poll.bar.set_text(Some(&tr_args(
                        "{done} / {total}",
                        &[("done", &done.to_string()), ("total", &total.to_string())],
                    )));
                    ui_poll.status_row.set_title(&tr("Fetching artwork…"));
                    ui_poll.status_row.set_subtitle(&name);
                }
                Ok(ImportMsg::Done(result)) => {
                    finish_import(&ui_poll, &refs_poll, &state_poll, *result);
                    return glib::ControlFlow::Break;
                }
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    state_poll.importing.set(false);
                    return glib::ControlFlow::Break;
                }
            }
        }
    });
}

/// Write every selected game to Steam, then fetch the artwork for each new
/// shortcut. Runs on a worker thread and reports per game progress, because
/// artwork downloads dominate the time. With Steam running the shortcuts go
/// through Steam's live API instead of the shortcuts.vdf file.
fn import_games_with_artwork(
    selected: &[(String, String)],
    sender: &mpsc::Sender<ImportMsg>,
    live: bool,
) -> Result<ImportSummary, String> {
    if live {
        return import_games_live(selected, sender);
    }
    let root = paths::steam_root().ok_or_else(|| tr("Steam installation not found"))?;
    let user = paths::active_user(&root, None);
    let games: Vec<steam::ImportGame> = selected
        .iter()
        .map(|(name, exe)| steam::ImportGame {
            name: name.clone(),
            exe: exe.clone(),
        })
        .collect();
    let imported = steam::import_games(&root, user.as_deref(), &games)
        .map_err(|error| format!("{error:#}"))?;
    let total = imported.added.len();
    let mut artwork_failed = 0usize;
    for (index, game) in imported.added.iter().enumerate() {
        let _ = sender.send(ImportMsg::Progress {
            done: index,
            total,
            name: game.name.clone(),
        });
        let library_game = steam::LibraryGame {
            appid: game.appid,
            name: game.name.clone(),
            exe: game.exe.clone(),
            icon: imported.grid_dir.join(format!("{}_icon.png", game.appid)),
            portrait: None,
            wide: None,
            hero: None,
        };
        let messages = artwork::ensure_artwork(&library_game, true);
        if messages
            .iter()
            .any(|line| line.contains(": FAIL") || line.ends_with(": no source"))
        {
            artwork_failed += 1;
        }
    }
    let _ = sender.send(ImportMsg::Progress {
        done: total,
        total,
        name: String::new(),
    });
    Ok(ImportSummary {
        added: total,
        skipped: imported.skipped.len(),
        artwork_failed,
        shortcuts_path: imported.shortcuts_path,
        live: false,
    })
}

/// The same import while Steam is running: each shortcut is added through
/// Steam's own live API (the CEF debug port), so Steam persists it instead of
/// dropping it on exit, and the artwork is pushed live right after the files
/// are written. Steam allocates the app id itself here.
fn import_games_live(
    selected: &[(String, String)],
    sender: &mpsc::Sender<ImportMsg>,
) -> Result<ImportSummary, String> {
    let root = paths::steam_root().ok_or_else(|| tr("Steam installation not found"))?;
    let user = paths::active_user(&root, None);
    let config = paths::config_dir(&root, user.as_deref())
        .ok_or_else(|| tr("No Steam user config found"))?;
    let shortcuts_path = config.join("shortcuts.vdf");
    let grid = paths::grid_dir(&config);
    paths::ensure_dir(&grid).map_err(|error| format!("{error:#}"))?;
    let total = selected.len();
    let mut added = 0usize;
    let mut skipped = 0usize;
    let mut artwork_failed = 0usize;
    for (index, (name, exe)) in selected.iter().enumerate() {
        let name = name.trim().to_string();
        let exe = exe.trim().trim_matches('"').to_string();
        if name.is_empty() || exe.is_empty() {
            continue;
        }
        let _ = sender.send(ImportMsg::Progress {
            done: index,
            total,
            name: name.clone(),
        });
        // Steam flushed the shortcuts added so far, so this also catches games
        // added earlier in this very loop.
        let entries = steam::read_shortcuts(&shortcuts_path).unwrap_or_default();
        if !steam::duplicate_shortcut_appids(&entries, &exe, &name).is_empty() {
            // Already there: the file import skips these too.
            skipped += 1;
            continue;
        }
        let start_dir = std::path::Path::new(&exe)
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned())
            .unwrap_or_default();
        let appid = live_artwork::add_shortcut_live(&name, &exe, &start_dir, "")
            .map_err(|error| format!("{name}: {error:#}"))?;
        added += 1;
        // Steam persists the new shortcut right after AddShortcut; wait for
        // that flush so the library refresh at the end sees the card.
        for _ in 0..30 {
            if let Ok(entries) = steam::read_shortcuts(&shortcuts_path)
                && entries.iter().any(|(id, _)| *id == appid)
            {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let library_game = steam::LibraryGame {
            appid,
            name: name.clone(),
            exe: exe.clone(),
            icon: grid.join(format!("{appid}_icon.png")),
            portrait: None,
            wide: None,
            hero: None,
        };
        let messages = artwork::ensure_artwork(&library_game, true);
        if messages
            .iter()
            .any(|line| line.contains(": FAIL") || line.ends_with(": no source"))
        {
            artwork_failed += 1;
        }
        let _ = live_artwork::apply_all_installed(appid, &grid);
    }
    let _ = sender.send(ImportMsg::Progress {
        done: total,
        total,
        name: String::new(),
    });
    Ok(ImportSummary {
        added,
        skipped,
        artwork_failed,
        shortcuts_path,
        live: true,
    })
}

fn finish_import(
    ui: &Rc<ImportUi>,
    refs: &Rc<UiRefs>,
    state: &Rc<ImportState>,
    result: Result<ImportSummary, String>,
) {
    state.importing.set(false);
    ui.rescan_button.set_sensitive(true);
    ui.select_all_row.set_sensitive(true);
    hide_progress(ui);
    match result {
        Ok(summary) => {
            let text = match (summary.added, summary.skipped) {
                (0, skipped) => tr_args(
                    "All selected games are already in Steam ({count}).",
                    &[("count", &skipped.to_string())],
                ),
                (added, 0) if summary.live => {
                    tr_args("Imported games: {count}.", &[("count", &added.to_string())])
                }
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
            ui.status_row.set_title(&text);
            if summary.artwork_failed > 0 {
                ui.status_row.set_subtitle(&tr_args(
                    "Artwork failed for {count} games.",
                    &[("count", &summary.artwork_failed.to_string())],
                ));
            } else {
                ui.status_row
                    .set_subtitle(&summary.shortcuts_path.to_string_lossy());
            }
            ui_common::toast(&ui.toast, &text);
            library::refresh(refs);
        }
        Err(error) => {
            ui.status_row.set_title(&tr("Import failed."));
            ui.status_row.set_subtitle(&error);
            ui_common::toast(&ui.toast, &error);
        }
    }
    update_import_button(ui, state);
}
