use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{artwork, live_artwork, paths, scan, sgdb, steam};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use crate::art_card::ArtCard;
use crate::artwork_ui::{self, ArtworkCatalog};
use crate::flow_keys;
use crate::i18n::{tr, tr_args};
use crate::{UiRefs, library, ui_builder, ui_common};
use std::collections::BTreeMap;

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
    navigation: adw::NavigationView,
    import_title: adw::WindowTitle,
    review_page: adw::NavigationPage,
    review_title: adw::WindowTitle,
    review_group: adw::PreferencesGroup,
    review_cards: adw::WrapBox,
    review_back: gtk::Button,
    review_import: gtk::Button,
    artwork_page: adw::NavigationPage,
    artwork_title: adw::WindowTitle,
    artwork_match_group: adw::PreferencesGroup,
    artwork_match_row: adw::ActionRow,
    artwork_match_button: gtk::Button,
    artwork_group: adw::PreferencesGroup,
    slots_host: gtk::Box,
    match_page: adw::NavigationPage,
    match_title: adw::WindowTitle,
    match_group: adw::PreferencesGroup,
    match_cards: adw::WrapBox,
}

/// One game on the review page: its artwork catalog and the choices the user
/// can still change before the import.
struct ReviewGame {
    name: String,
    exe: String,
    catalog: RefCell<Option<ArtworkCatalog>>,
    choices: RefCell<BTreeMap<String, String>>,
    card: RefCell<Option<ArtCard>>,
    slots: RefCell<Vec<artwork_ui::SlotCard>>,
    /// True while this game's artwork page is the visible one.
    open: Cell<bool>,
    /// Same-name releases the match page offers, from the name search.
    candidates: RefCell<Vec<artwork::SearchResult>>,
    /// The release the catalog came from, shown on the artwork page.
    matched: RefCell<Option<String>>,
    /// The Choose chip over the review card, shown when the name is ambiguous.
    chip: RefCell<Option<gtk::Button>>,
}

/// What the import worker needs to write one game's artwork, copied out of
/// the review page (the worker thread cannot hold the widgets).
#[derive(Clone)]
struct GameArtworkPlan {
    exe: String,
    catalog: Option<ArtworkCatalog>,
    choices: BTreeMap<String, String>,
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
    /// The games of the review page, rebuilt from the selection on every open.
    review: RefCell<Vec<Rc<ReviewGame>>>,
    /// The slots grid of the artwork page, replaced whenever a card is opened.
    slots_grid: RefCell<Option<artwork_ui::SlotGrid>>,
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
        navigation: builder.object("import_nav").expect("import navigation"),
        import_title: builder.object("import_title").expect("import title"),
        review_page: builder.object("review_page").expect("review page"),
        review_title: builder.object("review_title").expect("review title"),
        review_group: builder.object("review_group").expect("review group"),
        review_cards: builder.object("review_cards").expect("review cards"),
        review_back: builder.object("review_back").expect("review back"),
        review_import: builder.object("review_import").expect("review import"),
        artwork_page: builder.object("artwork_page").expect("artwork page"),
        artwork_title: builder.object("artwork_title").expect("artwork title"),
        artwork_match_group: builder
            .object("artwork_match_group")
            .expect("artwork match group"),
        artwork_match_row: builder
            .object("artwork_match_row")
            .expect("artwork match row"),
        artwork_match_button: builder
            .object("artwork_match_button")
            .expect("artwork match button"),
        artwork_group: builder.object("artwork_group").expect("artwork group"),
        slots_host: builder.object("slots_host").expect("slots host"),
        match_page: builder.object("match_page").expect("match page"),
        match_title: builder.object("match_title").expect("match title"),
        match_group: builder.object("match_group").expect("match group"),
        match_cards: builder.object("match_cards").expect("match cards"),
    });
    let state = Rc::new(ImportState {
        rows: RefCell::new(Vec::new()),
        cancel: RefCell::new(Arc::new(AtomicBool::new(false))),
        scan_token: Cell::new(0),
        importing: Cell::new(false),
        updating_checks: Cell::new(false),
        review: RefCell::new(Vec::new()),
        slots_grid: RefCell::new(None),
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
    ui.import_title.set_title(&tr("Import games from disk"));
    ui.review_title.set_title(&tr("Artwork"));
    ui.review_group.set_title(&tr("Selected games"));
    ui.review_group.set_description(Some(&tr(
        "Click a game to change its artwork. Games with several releases carry a Choose button on the card.",
    )));
    ui.artwork_match_group.set_title(&tr("Game match"));
    ui.artwork_match_group
        .set_description(Some(&tr("The artwork is taken from this game.")));
    ui.artwork_match_button.set_label(&tr("Change"));
    ui.artwork_title.set_title(&tr("Artwork"));
    ui.artwork_group.set_description(Some(&tr(
        "These images will be used for the game in your Steam library. Click an artwork to change its variant.",
    )));
    ui.review_back.set_label(&tr("Back"));
    ui.review_import.set_label(&tr("Import"));
    // Pages have their own heights: follow the visible page with the sheet.
    ui.navigation.connect_pushed({
        let dialog = dialog.clone();
        move |navigation| {
            flow_keys::trace(&format!(
                "nav push {:?}",
                navigation.visible_page().and_then(|page| page.tag())
            ));
            ui_common::hold_dialog_height(&dialog);
            ui_common::fit_dialog_to_content_later(&dialog);
        }
    });
    ui.navigation.connect_popped({
        let dialog = dialog.clone();
        move |navigation, page| {
            flow_keys::trace(&format!(
                "nav pop {:?} to {:?}",
                page.tag(),
                navigation.visible_page().and_then(|page| page.tag())
            ));
            ui_common::release_height_floor(&dialog);
            ui_common::fit_dialog_to_content_later(&dialog);
        }
    });

    install_import_escape(&dialog, &ui.navigation, &refs.window);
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
        move |_| open_review(&ui, &refs, &state)
    });
    ui.review_back.connect_clicked({
        let navigation = ui.navigation.clone();
        move |_| {
            navigation.pop();
        }
    });
    // The artwork page's match row opens the same picker the Choose chip on
    // a review card does, for the game the page currently shows.
    let open_match_for_page: Rc<dyn Fn()> = {
        let ui = ui.clone();
        let state = state.clone();
        Rc::new(move || {
            let game = state
                .review
                .borrow()
                .iter()
                .find(|game| game.open.get())
                .cloned();
            if let Some(game) = game {
                open_match_page(&ui, &game);
            }
        })
    };
    ui.artwork_match_button.connect_clicked({
        let open_match = open_match_for_page.clone();
        move |_| open_match()
    });
    ui.artwork_match_row.connect_activated({
        let open_match = open_match_for_page.clone();
        move |_| open_match()
    });
    ui.review_import.connect_clicked({
        let ui = ui.clone();
        let refs = refs.clone();
        let state = state.clone();
        move |_| {
            let plan: Vec<GameArtworkPlan> = state
                .review
                .borrow()
                .iter()
                .map(|game| GameArtworkPlan {
                    exe: game.exe.clone(),
                    catalog: game.catalog.borrow().clone(),
                    choices: game.choices.borrow().clone(),
                })
                .collect();
            ui.navigation.pop_to_tag("import-list");
            import_selected(&ui, &refs, &state, plan);
        }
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

/// Build the review page for the checked games: one card per game, its
/// artwork catalog loading in the background, and the choices still editable
/// before the import really runs.
fn open_review(ui: &Rc<ImportUi>, refs: &Rc<UiRefs>, state: &Rc<ImportState>) {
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
    while let Some(child) = ui.review_cards.first_child() {
        child.unparent();
    }
    let mut games: Vec<Rc<ReviewGame>> = Vec::new();
    for (name, exe) in selected {
        let game = Rc::new(ReviewGame {
            name,
            exe,
            catalog: RefCell::new(None),
            choices: RefCell::new(BTreeMap::new()),
            card: RefCell::new(None),
            slots: RefCell::new(Vec::new()),
            open: Cell::new(false),
            candidates: RefCell::new(Vec::new()),
            matched: RefCell::new(None),
            chip: RefCell::new(None),
        });
        // The library's 2:3 card, the same size as the add flow and the
        // Edit sheet: every card in the app keeps one size.
        let card = ArtCard::portraited(&game.name, &tr("Artwork"));
        card.pin_caption();
        card.button().set_tooltip_text(Some(&game.name));
        card.show_spinner();
        // A name that belongs to several releases gets a Choose button over
        // the card; it lists them the way the add dialog's match row does.
        let chip = gtk::Button::with_label(&tr("Choose game"));
        chip.add_css_class("osd");
        chip.add_css_class("match-chip");
        chip.set_halign(gtk::Align::End);
        chip.set_valign(gtk::Align::Start);
        chip.set_margin_top(6);
        chip.set_margin_end(6);
        chip.set_visible(false);
        chip.set_tooltip_text(Some(&tr(
            "Several games match this name. Pick the right one.",
        )));
        chip.connect_clicked({
            let ui = ui.clone();
            let game = game.clone();
            move |_| open_match_page(&ui, &game)
        });
        game.chip.replace(Some(chip.clone()));
        card.connect_clicked({
            let ui = ui.clone();
            let state = state.clone();
            let game = game.clone();
            move || open_artwork_page(&ui, &state, &game)
        });
        // The Choose chip sits beside the card in an overlay, not inside the
        // card's own button: a button inside a button never gets the click,
        // the card's handler swallowed it and opened the artwork page.
        let holder = gtk::Overlay::new();
        holder.set_halign(gtk::Align::Center);
        holder.set_valign(gtk::Align::Start);
        holder.set_child(Some(&card.button()));
        holder.add_overlay(&chip);
        ui.review_cards.append(&holder);
        game.card.replace(Some(card));
        games.push(game);
    }
    ui.review_import.set_label(&tr_args(
        "Import selected games ({count})",
        &[("count", &games.len().to_string())],
    ));
    // The page keeps the games it lists: the catalog poller marks the open
    // one so late catalogs still fill its slots, and the confirm button reads
    // the choices from here.
    *state.review.borrow_mut() = games.clone();
    ui.navigation.push(&ui.review_page);
    load_review_catalogs(ui, &games);
    let _ = refs;
    // Rig hook: confirm the review without a mouse. The catalogs have arrived
    // by the time it fires, so the import reads the reviewed choices.
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_REVIEW_AUTO").is_some() {
        let button = ui.review_import.clone();
        glib::timeout_add_seconds_local_once(6, move || button.emit_clicked());
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_ARTWORK").is_some()
        && let Some(first) = games.first()
    {
        open_artwork_page(ui, state, first);
    }
}

/// Resolve the artwork catalog of every review game on worker threads (the
/// lookups are network bound) and fill the cards as the answers arrive.
fn load_review_catalogs(ui_ref: &Rc<ImportUi>, games: &[Rc<ReviewGame>]) {
    if games.is_empty() {
        return;
    }
    let (sender, receiver) = mpsc::channel::<(
        usize,
        Result<ArtworkCatalog, String>,
        Vec<artwork::SearchResult>,
    )>();
    for (index, game) in games.iter().enumerate() {
        let sender = sender.clone();
        let name = game.name.clone();
        thread::spawn(move || {
            // The same name search the add dialog makes, so a name that
            // belongs to several releases can offer them for picking.
            let candidates = artwork::search_games(&name, 8).unwrap_or_default();
            let result = artwork_ui::load_catalog(&name, None, false);
            let _ = sender.send((index, result, candidates));
        });
    }
    let games = games.to_vec();
    let ui_ref = ui_ref.clone();
    let mut pending = games.len();
    glib::timeout_add_local(Duration::from_millis(100), move || {
        let _sender = &sender;
        loop {
            match receiver.try_recv() {
                Ok((index, result, candidates)) => {
                    pending -= 1;
                    flow_keys::trace(&format!(
                        "catalog {index} {}",
                        match &result {
                            Ok(catalog) => format!(
                                "ok official={} assets={} store={:?} sgdb={:?} candidates={}",
                                catalog.official.len(),
                                catalog.assets.values().map(Vec::len).sum::<usize>(),
                                catalog.store_id,
                                catalog.sgdb_game.as_ref().map(|game| game.name.clone()),
                                candidates.len(),
                            ),
                            Err(err) => format!("err {err}"),
                        }
                    ));
                    let game = &games[index];
                    let ambiguous = matches!(
                        artwork::auto_suggestion(&game.name, &candidates),
                        artwork::AutoSuggestion::Ambiguous(_)
                    );
                    game.candidates.replace(candidates);
                    if ambiguous && let Some(chip) = game.chip.borrow().as_ref() {
                        chip.set_visible(true);
                        if std::env::var_os("NONSTEAM_TEST_OPEN_MATCH").is_some() {
                            open_match_page(&ui_ref, game);
                        }
                    }
                    if let Ok(catalog) = result {
                        if let Some(sgdb_game) = catalog.sgdb_game.as_ref() {
                            game.matched.replace(Some(sgdb_game.name.clone()));
                        }
                        let mut choices = game.choices.borrow_mut();
                        artwork_ui::seed_default_choices(&catalog, &mut choices);
                        flow_keys::trace(&format!(
                            "catalog {index} choices={} {:?}",
                            choices.len(),
                            choices.keys().collect::<Vec<_>>()
                        ));
                        drop(choices);
                        game.catalog.replace(Some(catalog));
                        refresh_review_card(game);
                        if game.open.get() {
                            refresh_artwork_slots(game);
                            refresh_artwork_match_row(&ui_ref, game);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return glib::ControlFlow::Break,
            }
        }
        if pending == 0 {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// Show the chosen portrait on a review card, the same URL the import would
/// write for that slot.
fn refresh_review_card(game: &ReviewGame) {
    let Some(card) = game.card.borrow().clone() else {
        return;
    };
    let catalog = game.catalog.borrow().clone();
    let choices = game.choices.borrow().clone();
    let url = catalog
        .as_ref()
        .and_then(|catalog| artwork_ui::selected_url(catalog, &choices, "portrait"));
    match url {
        Some(url) => {
            if let Some(texture) = ui_common::cached_texture(&url) {
                card.show_texture(Some(&texture));
            } else {
                card.show_spinner();
                let card = card.clone();
                ui_common::load_texture_async(url, move |texture| {
                    card.show_texture(texture.as_ref())
                });
            }
        }
        None => card.show_placeholder(&game.name),
    }
}

/// Open one game's artwork page, with a fresh set of slot cards bound to that
/// game and the variant picker available on top of the page.
fn open_artwork_page(ui: &Rc<ImportUi>, state: &Rc<ImportState>, game: &Rc<ReviewGame>) {
    for other in state.review.borrow().iter() {
        other.open.set(Rc::ptr_eq(other, game));
    }
    ui.artwork_title.set_title(&game.name);
    ui.artwork_group.set_title(&game.name);
    refresh_artwork_match_row(ui, game);
    // The grid is replaced whole: a reused one would keep the slot cards of
    // the previously opened game alive in its child list.
    if let Some(old) = state.slots_grid.borrow_mut().take() {
        old.unparent();
    }
    game.slots.borrow_mut().clear();
    let grid = artwork_ui::SlotGrid::new();
    ui.slots_host.append(&grid);
    *state.slots_grid.borrow_mut() = Some(grid.clone());
    for spec in artwork_ui::slot_specs().iter() {
        let key = spec.key.to_string();
        let game_for_click = game.clone();
        let dialog = ui.dialog.downgrade();
        let navigation = ui.navigation.downgrade();
        let card = artwork_ui::slot_card(spec.key, move || {
            let (Some(dialog), Some(navigation)) = (dialog.upgrade(), navigation.upgrade()) else {
                return;
            };
            let Some(catalog) = game_for_click.catalog.borrow().clone() else {
                return;
            };
            let current = game_for_click
                .choices
                .borrow()
                .get(&key)
                .map(|url| artwork_ui::PickerCurrent::from_url(url));
            let on_pick: Rc<dyn Fn(String)> = {
                let game = game_for_click.clone();
                let key = key.clone();
                Rc::new(move |url| {
                    game.choices.borrow_mut().insert(key.clone(), url);
                    refresh_artwork_slots(&game);
                    refresh_review_card(&game);
                })
            };
            let on_preview: artwork_ui::PreviewChangeFn = Rc::new(|_| {});
            artwork_ui::open_picker_page(
                &navigation,
                &dialog,
                &key,
                Some(&catalog),
                current,
                on_pick,
                on_preview,
                true,
            );
        });
        game.slots.borrow_mut().push(card.clone());
        grid.add_card(&card.button());
    }
    refresh_artwork_slots(game);
    ui.navigation.push(&ui.artwork_page);
}

fn refresh_artwork_slots(game: &ReviewGame) {
    let catalog = game.catalog.borrow().clone();
    let choices = game.choices.borrow().clone();
    for card in game.slots.borrow().iter() {
        card.show(catalog.as_ref(), &choices);
    }
}

/// Name the release the artwork came from on the artwork page.
fn refresh_artwork_match_row(ui: &ImportUi, game: &ReviewGame) {
    let label = game
        .matched
        .borrow()
        .clone()
        .unwrap_or_else(|| game.name.clone());
    ui.artwork_match_row.set_title(&label);
}

/// The same-name releases of one game as cards, like the add dialog's match
/// row. The pick loads that release's catalog and comes back here.
fn open_match_page(ui: &Rc<ImportUi>, game: &Rc<ReviewGame>) {
    ui.match_title.set_title(&game.name);
    ui.match_group.set_title(&game.name);
    while let Some(child) = ui.match_cards.first_child() {
        child.unparent();
    }
    let candidates = game.candidates.borrow().clone();
    if candidates.is_empty() {
        ui.match_group
            .set_description(Some(&tr("No other releases found for this name.")));
    } else {
        ui.match_group.set_description(Some(&tr(
            "Several releases share this name. Pick the one this shortcut is.",
        )));
    }
    let generation = Rc::new(Cell::new(0u64));
    let token = generation.get() + 1;
    generation.set(token);
    let candidates_first = candidates.first().cloned();
    // The release the artwork currently comes from carries the picker's
    // checkmark, so reopening the picker shows which one is in use.
    let current_id = game
        .catalog
        .borrow()
        .as_ref()
        .and_then(|catalog| catalog.sgdb_game.as_ref().map(|game| game.id));
    for item in candidates {
        let label = item.card_label();
        let card = ArtCard::new(Some(&label), &tr("Choose"));
        card.pin_caption();
        card.button().set_tooltip_text(Some(&label));
        card.set_portrait_size(160, 240);
        card.show_spinner();
        card.button().set_visible(true);
        card.connect_clicked({
            let ui = ui.clone();
            let game = game.clone();
            let item = item.clone();
            move || apply_match(&ui, &game, item.clone())
        });
        if Some(item.id) == current_id {
            let badge = gtk::Image::from_icon_name("object-select-symbolic");
            badge.add_css_class("picker-current-badge");
            badge.set_halign(gtk::Align::Start);
            badge.set_valign(gtk::Align::Start);
            badge.set_margin_top(6);
            badge.set_margin_start(6);
            badge.set_can_target(false);
            card.add_decoration(&badge);
        }
        load_match_card_art(&card, &item, generation.clone(), token);
        ui.match_cards.append(&card.button());
    }
    ui.navigation.push(&ui.match_page);
    if std::env::var_os("NONSTEAM_TEST_PICK_MATCH").is_some()
        && let Some(first) = candidates_first
    {
        apply_match(ui, game, first);
    }
}

/// Portrait of one release on the match page, the add flow's card art.
fn load_match_card_art(
    card: &ArtCard,
    item: &artwork::SearchResult,
    generation: Rc<Cell<u64>>,
    token: u64,
) {
    let card_for_url = card.clone();
    let name_for_url = item.card_label();
    let item_for_url = item.clone();
    ui_common::run_async(
        move || match item_for_url.source {
            artwork::MatchSource::Sgdb => sgdb::portrait_card_url(item_for_url.id),
            artwork::MatchSource::Steam => artwork::steam_portrait_card_url(item_for_url.id),
        },
        move |url| {
            if generation.get() != token {
                return;
            }
            if url.is_empty() {
                card_for_url.show_placeholder(&name_for_url);
                return;
            }
            let card = card_for_url.clone();
            let name = name_for_url.clone();
            let generation = generation.clone();
            ui_common::load_texture_async(url, move |texture| {
                if generation.get() != token {
                    return;
                }
                match texture {
                    Some(texture) => card.show_texture(Some(&texture)),
                    None => card.show_placeholder(&name),
                }
            });
        },
    );
}

/// Apply a picked release: rebuild the catalog for it, then refresh the card,
/// the artwork page and the match row. The match page pops back on success.
fn apply_match(ui: &Rc<ImportUi>, game: &Rc<ReviewGame>, item: artwork::SearchResult) {
    if let Some(card) = game.card.borrow().clone() {
        card.set_caption(Some(&item.card_label()));
        card.show_spinner();
    }
    game.matched.replace(Some(item.display_label()));
    let pick = artwork_ui::MatchPick {
        id: item.id,
        source: item.source,
    };
    let ui_for_done = ui.clone();
    let game_for_done = game.clone();
    let name = game.name.clone();
    ui_common::run_async(
        move || artwork_ui::load_catalog_for_pick(&name, pick),
        move |result| {
            let game = &game_for_done;
            match result {
                Ok(catalog) => {
                    let mut choices = game.choices.borrow_mut();
                    choices.clear();
                    artwork_ui::seed_default_choices(&catalog, &mut choices);
                    drop(choices);
                    game.catalog.replace(Some(catalog));
                    refresh_review_card(game);
                    if game.open.get() {
                        refresh_artwork_slots(game);
                        refresh_artwork_match_row(&ui_for_done, game);
                    }
                    if ui_for_done.navigation.visible_page_tag().as_deref() == Some("import-match")
                    {
                        ui_for_done.navigation.pop();
                    }
                }
                Err(error) => {
                    refresh_review_card(game);
                    ui_common::toast(
                        &ui_for_done.toast,
                        &format!("{}: {error}", tr("Artwork lookup failed")),
                    );
                }
            }
        },
    );
}

/// The review plan entry for an executable, compared the same way the Steam
/// import compares shortcuts (trimmed, without surrounding quotes).
fn plan_for_exe<'a>(plan: &'a [GameArtworkPlan], exe: &str) -> Option<&'a GameArtworkPlan> {
    let exe = exe.trim().trim_matches('"');
    plan.iter()
        .find(|plan| plan.exe.trim().trim_matches('"') == exe)
}

/// Write the artwork the review page settled on for this game, or the
/// automatic artwork when its catalog never arrived. Returns true when the
/// artwork could not be fully written.
fn write_game_artwork(
    plan: Option<&GameArtworkPlan>,
    appid: u32,
    name: &str,
    exe: &str,
    grid: &std::path::Path,
) -> bool {
    let reviewed = plan.and_then(|plan| {
        plan.catalog
            .as_ref()
            .map(|catalog| (catalog, &plan.choices))
    });
    flow_keys::trace(&format!(
        "artwork for {name} reviewed={}",
        reviewed.is_some()
    ));
    if let Some((catalog, choices)) = reviewed {
        let results = artwork::build_assets(
            &catalog.art,
            appid,
            grid,
            catalog.store_id,
            choices,
            None,
            Some(&catalog.native),
            true,
        );
        artwork::remember_artwork_tags(appid, &results, choices);
        let failed = results
            .iter()
            .any(|result| result.path.is_none() && !result.error.is_empty());
        if failed {
            artwork::generate_placeholder_art(name, appid, grid);
        }
        return failed;
    }
    let library_game = steam::LibraryGame {
        appid,
        name: name.to_string(),
        exe: exe.to_string(),
        icon: grid.join(format!("{appid}_icon.png")),
        portrait: None,
        wide: None,
        hero: None,
    };
    let messages = artwork::ensure_artwork(&library_game, true);
    messages
        .iter()
        .any(|line| line.contains(": FAIL") || line.ends_with(": no source"))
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
    if std::env::var_os("NONSTEAM_TEST_OPEN_REVIEW").is_some() {
        let ui = ui.clone();
        let refs = refs.clone();
        let state = state.clone();
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            open_review(&ui, &refs, &state)
        });
    } else if std::env::var("NONSTEAM_TEST_IMPORT_AUTO").is_ok_and(|value| value != "0") {
        let ui = ui.clone();
        let refs = refs.clone();
        let state = state.clone();
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            import_selected(&ui, &refs, &state, Vec::new())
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

fn import_selected(
    ui: &Rc<ImportUi>,
    refs: &Rc<UiRefs>,
    state: &Rc<ImportState>,
    plan: Vec<GameArtworkPlan>,
) {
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
        let result = import_games_with_artwork(&selected, &sender, live, plan);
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
    plan: Vec<GameArtworkPlan>,
) -> Result<ImportSummary, String> {
    if live {
        return import_games_live(selected, sender, &plan);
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
        let game_plan = plan_for_exe(&plan, &game.exe);
        if write_game_artwork(
            game_plan,
            game.appid,
            &game.name,
            &game.exe,
            &imported.grid_dir,
        ) {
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
    plan: &[GameArtworkPlan],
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
        if write_game_artwork(plan_for_exe(plan, &exe), appid, &name, &exe, &grid) {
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

/// Escape goes back one page inside the import navigation (review, artwork,
/// variant picker) and closes the import sheet only from the scan list.
/// Without this, libadwaita's own dialog Escape closed the whole sheet from
/// every page.
///
/// The controller hangs on the dialog content and on the main window: a
/// stacked sheet can lose widget focus to the shared window (as the Edit
/// sheet does), and then a root-only controller never saw the key. The top
/// dialog guard keeps a child dialog of another kind in charge of its own
/// Escape.
fn install_import_escape(
    dialog: &adw::Dialog,
    navigation: &adw::NavigationView,
    window: &adw::ApplicationWindow,
) {
    let Some(root) = dialog.child() else {
        return;
    };
    let targets: Vec<gtk::Widget> = vec![
        root.upcast::<gtk::Widget>(),
        window.clone().upcast::<gtk::Widget>(),
    ];
    let attached: Rc<RefCell<Vec<(gtk::Widget, gtk::EventControllerKey)>>> =
        Rc::new(RefCell::new(Vec::new()));
    for target in targets {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let dialog_weak = dialog.downgrade();
        let navigation_weak = navigation.downgrade();
        keys.connect_key_pressed(move |_, key, _, state| {
            if key != gtk::gdk::Key::Escape
                || state.intersects(
                    gtk::gdk::ModifierType::CONTROL_MASK
                        | gtk::gdk::ModifierType::ALT_MASK
                        | gtk::gdk::ModifierType::META_MASK,
                )
            {
                return glib::Propagation::Proceed;
            }
            let Some(dialog) = dialog_weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if !crate::dialog_is_top(&dialog) {
                return glib::Propagation::Proceed;
            }
            if let Some(navigation) = navigation_weak.upgrade()
                && navigation.visible_page_tag().as_deref() != Some("import-list")
            {
                let _ = navigation.pop();
                return glib::Propagation::Stop;
            }
            dialog.close();
            glib::Propagation::Stop
        });
        target.add_controller(keys.clone());
        attached.borrow_mut().push((target, keys));
    }
    dialog.connect_closed(move |_| {
        for (target, keys) in attached.borrow_mut().drain(..) {
            target.remove_controller(&keys);
        }
    });
}
