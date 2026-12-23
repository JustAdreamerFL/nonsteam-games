use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{artwork, detection, live_artwork, paths, sgdb, shortcut, steam};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

/// After the first drop inside a dialog, tell the user once that dropping a
/// game file on the main window works too. Persisted in the app config so
/// the tip is not repeated in later runs.
pub(crate) fn note_drop_hint(toast: &adw::ToastOverlay) {
    if nonsteam_core::config::exists_in_config("main-drop-hint") {
        return;
    }
    let _ = nonsteam_core::config::write_config("main-drop-hint", "1\n");
    ui_common::toast(
        toast,
        &tr("Tip: you can also drop a game file onto the main window."),
    );
}

use crate::artwork_ui::{self, ArtworkCatalog};
use crate::i18n::{tr, tr_args};
use crate::ui_common;
use crate::{UiRefs, add_search, import_dialog, library, ui_builder};

type Rebuild = Rc<dyn Fn()>;
type RebuildHolder = Rc<RefCell<Option<Rebuild>>>;
type DisplayMatch = Rc<dyn Fn(artwork::SearchResult)>;
type MatchClick = Rc<dyn Fn(artwork::SearchResult)>;

#[derive(Default, Clone)]
struct AddState {
    path: Option<PathBuf>,
    name: String,
    results: Vec<artwork::SearchResult>,
    selected: Option<artwork::SearchResult>,
}

pub fn open_add_dialog(refs: &Rc<UiRefs>) {
    open_add_dialog_with(refs, None);
}

pub fn open_add_dialog_with(refs: &Rc<UiRefs>, initial_path: Option<PathBuf>) {
    let dialog_builder = ui_builder("add-dialog");
    let dialog: adw::Dialog = dialog_builder.object("add_dialog").expect("add dialog");
    let add_toast: adw::ToastOverlay = dialog_builder.object("add_toast").expect("add toast");
    let navigation: adw::NavigationView = dialog_builder.object("navigation").expect("navigation");
    // While a drag hovers, the sheet becomes transparent so the single
    // main-window drop overlay shows through the whole app window. The
    // AdwDialog widget spans the full window (including the dim backdrop),
    // so its drop target catches a drag anywhere over the open app.
    crate::drop::register_veil(&dialog);
    #[cfg(not(windows))]
    crate::drop::install_target(&dialog);

    let builder = ui_builder("add-select");
    let select_page: adw::NavigationPage = builder.object("select_page").expect("select page");
    let select_title: adw::WindowTitle = builder.object("select_title").expect("select title");
    let executable_group: adw::PreferencesGroup = builder
        .object("executable_group")
        .expect("executable group");
    let executable_row: adw::ActionRow = builder.object("executable_row").expect("executable row");
    let drop_hint: adw::ActionRow = builder.object("drop_hint").expect("drop hint");
    let import_hint: adw::ActionRow = builder.object("import_hint").expect("import hint");
    let import_button: gtk::Button = builder.object("import_button").expect("import button");
    let choose_button: gtk::Button = builder.object("choose_button").expect("choose button");
    let name_row: adw::EntryRow = builder.object("name_row").expect("name row");
    let match_group: adw::PreferencesGroup = builder.object("match_group").expect("match group");
    // The match section shows the shared artwork card (the library grid card)
    // instead of a list row: a click anywhere on the card opens the artwork
    // step where each slot's variant can be changed.
    let match_spinner = adw::Spinner::new();
    match_spinner.set_valign(gtk::Align::Center);
    match_spinner.set_visible(false);
    let match_status = gtk::Label::new(Some(&tr("Search to find a match")));
    match_status.set_xalign(0.0);
    match_status.set_wrap(true);
    match_status.set_hexpand(true);
    match_status.add_css_class("dim-label");
    let match_status_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    match_status_row.append(&match_spinner);
    match_status_row.append(&match_status);
    // The match cards live in their own vertical box of centered rows. One
    // clear winner gets the full 220x330 card; a tie between same-named
    // releases shows one smaller card per version so the user can pick.
    let match_cards_box = adw::WrapBox::new();
    match_cards_box.set_align(0.5);
    match_cards_box.set_child_spacing(10);
    match_cards_box.set_line_spacing(10);
    match_cards_box.set_halign(gtk::Align::Fill);
    match_cards_box.set_visible(false);
    let match_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
    match_box.set_margin_top(8);
    match_box.set_margin_bottom(8);
    match_box.set_margin_start(12);
    match_box.set_margin_end(12);
    match_box.append(&match_status_row);
    match_box.append(&match_cards_box);
    match_group.add(&match_box);
    let search_button: gtk::Button = builder.object("search_button").expect("search button");
    let continue_button: gtk::Button = builder.object("continue_button").expect("continue button");

    dialog.set_title(&tr("Add Game"));
    select_page.set_title(&tr("Add Game"));
    // The visible header title is the page's own WindowTitle, not the
    // dialog title, so it needs the translated string too.
    select_title.set_title(&tr("Add Game"));
    executable_group.set_title(&tr("Game executable"));
    executable_row.set_title(&tr("Game executable"));
    executable_row.set_subtitle(&tr("Choose the game executable first."));
    drop_hint.set_title(&tr("Drag and drop"));
    drop_hint.set_subtitle(&tr(
        "You can also drop a game .exe here. It works the same as Choose…",
    ));
    import_hint.set_title(&tr("Import games from disk"));
    import_hint.set_subtitle(&tr(
        "Finds games installed on this computer and adds them to Steam in one go.",
    ));
    import_button.set_label(&tr("Import…"));
    // The import sheet stacks over this one: its own dialog kind is separate
    // from the add guard, and closing it returns to the wizard as it was.
    import_button.connect_clicked({
        let refs = refs.clone();
        move |_| import_dialog::open_import_dialog(&refs)
    });
    // Rig hook: mouse input does not reach the SDK sandbox, so the stacked
    // import sheet is captured by pressing the button from inside.
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_IMPORT_FROM_ADD").is_some() {
        let import_button = import_button.clone();
        glib::timeout_add_seconds_local_once(2, move || import_button.emit_clicked());
    }
    choose_button.set_label(&tr("Choose…"));
    name_row.set_title(&tr("Game name"));
    // No name and no Steam search until an executable is loaded: the row
    // (with its Search Steam button) stays out of the form entirely and
    // only appears after a file is chosen or dropped.
    name_row.set_visible(false);
    name_row.set_sensitive(false);
    search_button.set_sensitive(false);
    search_button.set_label(&tr("Search"));
    continue_button.set_label(&tr("Continue"));
    continue_button.set_sensitive(false);
    match_group.set_title(&tr("Game match"));
    // One fixed description for every match state. Its wrapped height is
    // part of the sheet height, so swapping or clearing it when the search
    // starts and when the result lands would resize the dialog each time.
    match_group.set_description(Some(&tr(
        "Generated artwork is used when there is no match. Use Search to pick a match.",
    )));
    match_group.set_visible(false);
    // Enter on the focused rows runs their action, so the keyboard never
    // lands on a row that ignores the key.
    crate::flow_keys::install_return_action(&executable_row, {
        let choose_button = choose_button.clone();
        Rc::new(move || choose_button.emit_clicked())
    });

    // Where keyboard focus returns when a pushed page pops back to the
    // select page: the card, button or field that was used to leave it, so
    // returning from Artwork does not snatch focus to the name row at the top
    // and scroll the sheet away from the card the user just picked.
    let return_focus: Rc<RefCell<Option<gtk::Widget>>> = Rc::new(RefCell::new(None));
    navigation.push(&select_page);
    navigation.connect_popped({
        let dialog = dialog.clone();
        let nav_for_focus = navigation.clone();
        let name_row_for_focus = name_row.clone();
        let choose_for_focus = choose_button.clone();
        let return_focus = return_focus.clone();
        move |_, page| {
            #[cfg(debug_assertions)]
            crate::flow_keys::trace(&format!("popped page {:?}", page.title()));
            dialog.set_title(&tr("Add Game"));
            ui_common::release_height_floor(&dialog);
            ui_common::fit_dialog_to_content_later(&dialog);
            let nav = nav_for_focus.clone();
            let name_row = name_row_for_focus.clone();
            let choose = choose_for_focus.clone();
            let return_focus = return_focus.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(160), move || {
                if nav.visible_page_tag().as_deref() != Some("add-select") {
                    return;
                }
                if let Some(widget) = return_focus.borrow().clone()
                    && widget.is_mapped()
                    && widget.is_sensitive()
                {
                    widget.grab_focus();
                    return;
                }
                if name_row.is_visible() && name_row.is_sensitive() {
                    name_row.grab_focus();
                } else {
                    choose.grab_focus();
                }
            });
        }
    });
    // Every page has its own height, so the sheet follows the page that is
    // being shown and not only the one it is returning to. A page that is
    // still filling in measures short for a moment, so the height the sheet
    // already has becomes a floor: pushing a page can grow the dialog but never
    // shrink it, which is what made it collapse for a frame on the way to the
    // Steam search. The floor is dropped again when the page is popped.
    navigation.connect_pushed({
        let dialog = dialog.clone();
        move |navigation| {
            #[cfg(debug_assertions)]
            crate::flow_keys::trace(&format!(
                "pushed page visible={:?}",
                navigation.visible_page_tag()
            ));
            ui_common::hold_dialog_height(&dialog);
            ui_common::fit_dialog_to_content_later(&dialog);
        }
    });
    dialog.connect_closed(|dialog| {
        #[cfg(debug_assertions)]
        crate::flow_keys::trace(&format!("add dialog closed, title={:?}", dialog.title()));
        let _ = dialog;
    });

    let state = Rc::new(RefCell::new(AddState::default()));

    // The match cards and the status line above them. Each card shows the
    // matched game's artwork (Steam's official portrait) and its caption is
    // the game name with the release year when Steam provides one, so same
    // named releases are distinguishable. An outdated artwork fetch is
    // discarded through the generation counter.
    let match_generation = Rc::new(Cell::new(0u64));
    let match_click: Rc<RefCell<Option<MatchClick>>> = Rc::new(RefCell::new(None));
    let hide_match_ui: Rc<dyn Fn()> = {
        let match_cards_box = match_cards_box.clone();
        let match_generation = match_generation.clone();
        Rc::new(move || {
            match_generation.set(match_generation.get() + 1);
            while let Some(child) = match_cards_box.first_child() {
                child.unparent();
            }
            match_cards_box.set_opacity(1.0);
            match_cards_box.set_can_target(true);
            match_cards_box.set_visible(false);
        })
    };
    // Build the grid in the same tick as the answer, but keep it invisible
    // until the sheet has finished animating to the height the cards need.
    // Otherwise the first frames show clipped blank cards while the sheet
    // grows and the scroller jumps to the new first row. `selected` is the
    // card that represents the already-picked match, so focus knows where to
    // return after the Artwork page pops back here.
    let show_matches: Rc<dyn Fn(Vec<artwork::SearchResult>, Option<u64>)> = {
        let hide_match_ui = hide_match_ui.clone();
        let match_cards_box = match_cards_box.clone();
        let match_generation = match_generation.clone();
        let match_click = match_click.clone();
        let return_focus = return_focus.clone();
        Rc::new(move |results, selected| {
            hide_match_ui();
            let token = match_generation.get();
            let single = results.len() == 1;
            let (width, height) = if single { (220, 330) } else { (160, 240) };
            let mut cards = Vec::new();
            for item in results {
                let label = item.card_label();
                let card =
                    crate::art_card::ArtCard::new(Some(&label), &crate::art_card::edit_label());
                card.pin_caption();
                // The caption ellipsizes long titles on the narrow match
                // cards; hovering the card shows the full label.
                card.button().set_tooltip_text(Some(&label));
                card.set_portrait_size(width, height);
                card.show_spinner();
                card.button().set_visible(true);
                let card_button = card.button();
                if selected == Some(item.id) {
                    return_focus.replace(Some(card_button.clone().upcast()));
                }
                let item_for_click = item.clone();
                let click = match_click.clone();
                let return_focus_for_click = return_focus.clone();
                let button_for_click = card_button.clone();
                card_button.connect_clicked(move |_| {
                    return_focus_for_click.replace(Some(button_for_click.clone().upcast()));
                    if let Some(handler) = click.borrow().clone() {
                        handler(item_for_click.clone());
                    }
                });
                load_match_art(&card, &item, match_generation.clone(), token);
                cards.push(card);
            }
            for card in &cards {
                match_cards_box.append(&card.button());
            }
            match_cards_box.set_opacity(0.0);
            match_cards_box.set_can_target(false);
            match_cards_box.set_visible(true);
            let cards_box = match_cards_box.clone();
            let generation = match_generation.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                if generation.get() != token {
                    return;
                }
                cards_box.set_opacity(1.0);
                cards_box.set_can_target(true);
            });
        })
    };

    // Display one explicit match: a pick from the Steam search page or the
    // matching-game list.
    let display_match: DisplayMatch = {
        let state = state.clone();
        let show_matches = show_matches.clone();
        Rc::new(move |picked| {
            show_matches(vec![picked.clone()], Some(picked.id));
            let mut value = state.borrow_mut();
            value.results.clear();
            value.selected = Some(picked);
        })
    };

    // The quick automatic suggestion pass. The full store search lives on its
    // own page and is opened by the Search Steam button.
    let run_auto_search: Rc<dyn Fn()> = {
        let state = state.clone();
        let match_group = match_group.clone();
        let match_status = match_status.clone();
        let match_spinner = match_spinner.clone();
        let show_matches = show_matches.clone();
        let hide_match_ui = hide_match_ui.clone();
        let name_row = name_row.clone();
        let add_toast = add_toast.clone();
        // The loading state is a spinner in the prefix of the match row,
        // with the subtitle saying what is happening. The row, the group
        // description and the spinner all keep their places through the
        // search and the result, so the sheet height never changes while
        // the spinner is up. Everything that belongs to the searching state
        // is set synchronously before the fit below, so the group and the
        // spinner appear in the same frame.
        let navigation = navigation.clone();
        let dialog = dialog.clone();
        Rc::new(move || {
            let term = name_row.text().trim().to_string();
            match_group.set_visible(true);
            match_status.set_tooltip_text(None);
            if term.is_empty() {
                match_spinner.set_visible(false);
                hide_match_ui();
                match_status.set_label(&tr("Enter a game name first."));
                ui_common::fit_dialog_to_content_later(&dialog);
                return;
            }
            match_spinner.set_visible(true);
            hide_match_ui();
            match_status.set_label(&tr("Searching…"));
            {
                let mut value = state.borrow_mut();
                value.results.clear();
                value.selected = None;
            }
            // Grow the sheet as soon as the match rows appear, so the dialog
            // does not stay at the empty-state height while Steam answers.
            ui_common::fit_dialog_to_content_later(&dialog);
            let state = state.clone();
            let match_status = match_status.clone();
            let show_matches = show_matches.clone();
            let hide_match_ui = hide_match_ui.clone();
            let match_spinner = match_spinner.clone();
            let navigation = navigation.clone();
            let dialog_for_done = dialog.clone();
            let add_toast = add_toast.clone();
            let term_for_search = term.clone();
            ui_common::run_async(
                move || artwork::search_games(&term_for_search, 8),
                move |result| {
                    match_spinner.set_visible(false);
                    match result {
                        Ok(results) if results.is_empty() => {
                            state.borrow_mut().results.clear();
                            state.borrow_mut().selected = None;
                            hide_match_ui();
                            match_status.set_label(&tr("No match"));
                        }
                        Ok(results) => match artwork::auto_suggestion(&term, &results) {
                            artwork::AutoSuggestion::Match(first) => {
                                match_status.set_label("");
                                match_status.set_tooltip_text(None);
                                show_matches(vec![first.clone()], Some(first.id));
                                let mut value = state.borrow_mut();
                                value.selected = Some(first);
                                value.results = results;
                                drop(value);
                            }
                            artwork::AutoSuggestion::Ambiguous(candidates) => {
                                show_matches(candidates.clone(), None);
                                let mut value = state.borrow_mut();
                                value.selected = None;
                                value.results = candidates;
                                drop(value);
                                match_status
                                    .set_label(&tr("Pick the game that matches your executable."));
                                ui_common::toast(
                                    &add_toast,
                                    &tr("Several games match this name. Pick the right one."),
                                );
                            }
                            artwork::AutoSuggestion::None => {
                                state.borrow_mut().results.clear();
                                state.borrow_mut().selected = None;
                                hide_match_ui();
                                match_status.set_label(&tr("No match"));
                            }
                        },
                        Err(error) => {
                            state.borrow_mut().selected = None;
                            hide_match_ui();
                            match_status.set_label(&format!("{}: {error}", tr("Search failed")));
                            match_status.set_tooltip_text(Some(&error.to_string()));
                        }
                    }
                    if navigation.visible_page_tag().as_deref() == Some("add-select") {
                        ui_common::fit_dialog_to_content_later(&dialog_for_done);
                    }
                },
            );
        })
    };

    let apply_path: Rc<dyn Fn(PathBuf)> = {
        let state = state.clone();
        let executable_row = executable_row.clone();
        let name_row = name_row.clone();
        let search_button = search_button.clone();
        let run_auto_search = run_auto_search.clone();
        Rc::new(move |path| {
            // A shortcut file (.desktop, .url, .lnk) is not the game itself:
            // add the executable it launches instead.
            let path = shortcut::target(&path).unwrap_or(path);
            let detected = detection::detect_name(&path);
            executable_row.set_subtitle(&path.to_string_lossy());
            {
                let mut value = state.borrow_mut();
                value.path = Some(path);
                value.name = detected.clone();
                value.results.clear();
                value.selected = None;
            }
            name_row.set_visible(true);
            name_row.set_sensitive(true);
            search_button.set_sensitive(true);
            name_row.set_text(&detected);
            run_auto_search();
            name_row.grab_focus();
        })
    };

    // Dropping into the dialog applies the file like before and shows the
    // one-time tip that the main window accepts drops as well.
    let drop_path: Rc<dyn Fn(PathBuf)> = {
        let apply_path = apply_path.clone();
        let add_toast = add_toast.clone();
        Rc::new(move |path| {
            apply_path(path);
            note_drop_hint(&add_toast);
        })
    };
    let drop_token = crate::drop::push_receiver(drop_path.clone());
    {
        let veil = dialog.clone();
        dialog.connect_closed(move |_| {
            crate::drop::pop_receiver(drop_token);
            crate::drop::unregister_veil(&veil);
        });
    }

    choose_button.connect_clicked({
        let parent_window = refs.window.clone();
        let apply_path = apply_path.clone();
        move |_| {
            let chooser = gtk::FileDialog::builder()
                .title(tr("Select the game executable"))
                .build();
            let apply_path = apply_path.clone();
            chooser.open(
                Some(&parent_window),
                None::<&gio::Cancellable>,
                move |result| {
                    let Ok(file) = result else {
                        return;
                    };
                    if let Some(path) = file.path() {
                        apply_path(path);
                    }
                },
            );
        }
    });

    // A finished add with Add another on returns here. Clear the previous game
    // so the next one starts from an empty form instead of looking unfinished.
    let reset_form: Rc<dyn Fn()> = {
        let state = state.clone();
        let executable_row = executable_row.clone();
        let name_row = name_row.clone();
        let search_button = search_button.clone();
        let continue_button = continue_button.clone();
        let match_status = match_status.clone();
        let hide_match_ui = hide_match_ui.clone();
        let match_spinner = match_spinner.clone();
        let choose_button = choose_button.clone();
        let dialog = dialog.clone();
        Rc::new(move || {
            executable_row.set_subtitle(&tr("Choose the game executable first."));
            name_row.set_text("");
            name_row.set_visible(false);
            name_row.set_sensitive(false);
            search_button.set_sensitive(false);
            continue_button.set_sensitive(false);
            match_group.set_visible(false);
            match_spinner.set_visible(false);
            hide_match_ui();
            match_status.set_label(&tr("Search to find a match"));
            match_status.set_tooltip_text(None);
            let mut value = state.borrow_mut();
            value.path = None;
            value.name.clear();
            value.results.clear();
            value.selected = None;
            drop(value);
            // The name row and the match group leaving the page shrinks the
            // sheet back to the pick-only height.
            ui_common::fit_dialog_to_content_later(&dialog);
            let choose_button = choose_button.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
                choose_button.grab_focus();
            });
        })
    };

    // Move the wizard to the artwork step. Reached by Enter or Continue on
    // the select page and by picking a match on the Change or Steam search
    // pages, which replaces the picked page so Back returns to the form.
    let go_to_artwork: Rc<dyn Fn()> = {
        let dialog = dialog.clone();
        let navigation = navigation.clone();
        let state = state.clone();
        let name_row = name_row.clone();
        let refs = refs.clone();
        let reset_form = reset_form.clone();
        let add_toast = add_toast.clone();
        Rc::new(move || {
            #[cfg(debug_assertions)]
            crate::flow_keys::trace(&format!(
                "go_to_artwork from {:?}",
                navigation.visible_page_tag()
            ));
            if navigation.visible_page_tag().as_deref() == Some("add-artwork") {
                return;
            }
            let value = state.borrow().clone();
            // A pick can carry the canonical spelling of the same game
            // ("Forza Horizon 4" for a typed "ForzaHorizon4"). Adopt it so the
            // saved shortcut keeps the words the search matched on.
            if let Some(picked) = value.selected.as_ref()
                && let Some(canonical) = artwork::canonical_name(&name_row.text(), &picked.name)
            {
                name_row.set_text(&canonical);
            }
            let name = name_row.text().trim().to_string();
            if value.path.is_none() || name.is_empty() {
                return;
            }
            let review = build_review_page(
                &refs,
                &dialog,
                &navigation,
                &name,
                value.selected.clone(),
                value.path.clone(),
                reset_form.clone(),
                &add_toast,
            );
            let from_subpage = matches!(
                navigation.visible_page_tag().as_deref(),
                Some("add-search") | Some("add-match")
            );
            if from_subpage {
                navigation.pop_to_tag("add-select");
            }
            dialog.set_title(&tr("Artwork"));
            navigation.push(&review);
            // The artwork page is taller than the form (the match card is
            // absent when no game was found), so pin its height in this tick,
            // before the slide draws. Otherwise the sheet height animation
            // runs while the page slides in and reads as the dialog slowly
            // growing after the transition starts.
            ui_common::fit_dialog_now(&dialog);
            #[cfg(debug_assertions)]
            crate::flow_keys::trace(&format!(
                "after push visible={:?}",
                navigation.visible_page_tag()
            ));
        })
    };

    let open_search_page: Rc<dyn Fn()> = {
        let navigation = navigation.clone();
        let dialog = dialog.clone();
        let name_row = name_row.clone();
        let display_match = display_match.clone();
        let go_to_artwork = go_to_artwork.clone();
        let return_focus = return_focus.clone();
        let search_button = search_button.clone();
        Rc::new(move || {
            if navigation.visible_page_tag().as_deref() == Some("add-search") {
                return;
            }
            return_focus.replace(Some(search_button.clone().upcast()));
            let query = name_row.text().trim().to_string();
            let display_match = display_match.clone();
            let go_to_artwork = go_to_artwork.clone();
            let on_pick: Rc<dyn Fn(artwork::SearchResult)> = Rc::new(move |picked| {
                display_match(picked);
                go_to_artwork();
            });
            // The page's search field edits the dialog's name row, so a name
            // typed there is the one the match and the shortcut are saved with.
            let name_row_for_query = name_row.clone();
            let on_query: Rc<dyn Fn(&str)> = Rc::new(move |text| name_row_for_query.set_text(text));
            let page = add_search::build_search_page(&dialog, &query, on_query, on_pick);
            dialog.set_title(&tr("Search games"));
            navigation.push(&page);
            // The sheet takes the search page's height in this same tick,
            // before the slide transition draws its first frame: the
            // results spinner then shows together with the heading and the
            // entry instead of being clipped below the sheet edge until
            // the height animation catches up.
            ui_common::fit_dialog_now(&dialog);
        })
    };
    search_button.connect_clicked({
        let open_search_page = open_search_page.clone();
        move |_| open_search_page()
    });

    name_row.connect_changed({
        let continue_button = continue_button.clone();
        let state = state.clone();
        move |row| {
            let ready = state.borrow().path.is_some() && !row.text().trim().is_empty();
            continue_button.set_sensitive(ready);
        }
    });

    // Enter in the name field is the wizard's Continue: after choosing the
    // executable the name row gets focus, so pressing Enter lands on the
    // artwork page. Searching Steam stays on its own button.
    let continue_for_name = continue_button.clone();
    let go_to_artwork_for_name = go_to_artwork.clone();
    let return_focus_for_name = return_focus.clone();
    let name_row_for_return = name_row.clone();
    crate::flow_keys::install_return_action(
        &name_row,
        Rc::new(move || {
            #[cfg(debug_assertions)]
            crate::flow_keys::trace("name row return action");
            if continue_for_name.is_sensitive() {
                return_focus_for_name.replace(Some(name_row_for_return.clone().upcast()));
                go_to_artwork_for_name();
            }
        }),
    );

    continue_button.connect_clicked({
        let go_to_artwork = go_to_artwork.clone();
        let continue_button = continue_button.clone();
        let return_focus = return_focus.clone();
        move |_| {
            return_focus.replace(Some(continue_button.clone().upcast()));
            go_to_artwork();
        }
    });

    // Clicking a match card (the single winner or one card out of a tie)
    // selects that game and opens the artwork step, the same place Continue
    // leads to.
    *match_click.borrow_mut() = Some(Rc::new({
        let state = state.clone();
        let go_to_artwork = go_to_artwork.clone();
        move |picked: artwork::SearchResult| {
            {
                let mut value = state.borrow_mut();
                value.results.clear();
                value.selected = Some(picked);
            }
            go_to_artwork();
        }
    }));

    let had_initial_path = initial_path.is_some();
    if let Some(path) = initial_path {
        apply_path(path);
        #[cfg(debug_assertions)]
        if std::env::var_os("NONSTEAM_TEST_CONTINUE").is_some() {
            let continue_button = continue_button.clone();
            glib::timeout_add_seconds_local_once(4, move || {
                continue_button.emit_clicked();
            });
        }
    }

    if let Some(root) = dialog.child() {
        crate::flow_keys::install_enter_activates_button(&root);
    }
    install_add_escape(&dialog, &navigation);
    #[cfg(debug_assertions)]
    if let Ok(path) = std::env::var("NONSTEAM_TEST_DROP_IN_ADD") {
        let drop_path = drop_path.clone();
        glib::timeout_add_seconds_local_once(2, move || drop_path(PathBuf::from(path)));
    }

    // Debug harness: take the executable path while the dialog is already on
    // screen, which is what choosing a file does interactively.
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("NONSTEAM_TEST_ADD_EXE_LATE") {
        let apply_path = apply_path.clone();
        let path = PathBuf::from(path);
        glib::timeout_add_seconds_local_once(4, move || {
            apply_path(path);
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_SEARCH_BUTTON").is_some() {
        let search_button = search_button.clone();
        glib::timeout_add_seconds_local_once(2, move || search_button.emit_clicked());
    }

    // Debug harness: open the store search page directly, without an
    // executable, so the search page can be inspected on its own. An optional
    // name is typed first, which is the state the page is reached from when the
    // user fills the form before pressing Search Steam.
    #[cfg(debug_assertions)]
    {
        let search = std::env::var_os("NONSTEAM_TEST_OPEN_SEARCH");
        let name = std::env::var_os("NONSTEAM_TEST_NAME");
        if search.is_some() || name.is_some() {
            let navigation = navigation.clone();
            let dialog = dialog.clone();
            if let Some(name) = name {
                let name_row = name_row.clone();
                let name = name.to_string_lossy().to_string();
                glib::timeout_add_seconds_local_once(1, move || name_row.set_text(&name));
            }
            if let Some(query) = search {
                let query = query.to_string_lossy().to_string();
                glib::timeout_add_seconds_local_once(2, move || {
                    let page = add_search::build_search_page(
                        &dialog,
                        &query,
                        Rc::new(|_| {}),
                        Rc::new(|_| {}),
                    );
                    dialog.set_title(&tr("Search games"));
                    navigation.push(&page);
                    ui_common::fit_dialog_now(&dialog);
                });
            }
        }
    }

    crate::present_dialog("add", &dialog, &refs.window);
    #[cfg(debug_assertions)]
    crate::flow_keys::trace("add dialog presented");
    if !had_initial_path {
        crate::flow_keys::focus_when_ready(choose_button.clone().upcast(), "choose");
    } else {
        let name_row = name_row.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            name_row.grab_focus();
        });
    }
    // Pin the opening page too, like every other dialog that fits. Without
    // this the select page keeps libadwaita's own natural height, which can
    // come up a few pixels short against its scroller and shows a scrollbar
    // on hover over content that visibly fits.
    ui_common::fit_dialog_to_content_later(&dialog);
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_SHOW_DROP").is_some() {
        glib::timeout_add_seconds_local_once(2, || crate::drop::set_hover(true));
    }
}

/// Escape goes back one page inside the Add Game navigation and closes the
/// dialog on its first page, matching every other dialog's Escape close even
/// when focus sits in an entry or a list row.
fn install_add_escape(dialog: &adw::Dialog, navigation: &adw::NavigationView) {
    let Some(root) = dialog.child() else {
        return;
    };
    let dialog_weak = dialog.downgrade();
    let navigation_weak = navigation.downgrade();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if key != gdk::Key::Escape
            || state.intersects(
                gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::META_MASK,
            )
        {
            return glib::Propagation::Proceed;
        }
        if let Some(navigation) = navigation_weak.upgrade()
            && navigation.visible_page_tag().as_deref() != Some("add-select")
        {
            let _ = navigation.pop();
            return glib::Propagation::Stop;
        }
        if let Some(dialog) = dialog_weak.upgrade() {
            dialog.close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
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

#[allow(clippy::too_many_arguments)]
fn build_review_page(
    refs: &Rc<UiRefs>,
    parent: &adw::Dialog,
    navigation: &adw::NavigationView,
    name: &str,
    selected: Option<artwork::SearchResult>,
    exe_path: Option<PathBuf>,
    reset_form: Rc<dyn Fn()>,
    toast_overlay: &adw::ToastOverlay,
) -> adw::NavigationPage {
    let builder = ui_builder("add-artwork");
    let page: adw::NavigationPage = builder.object("artwork_page").expect("artwork page");
    let artwork_title: adw::WindowTitle = builder.object("artwork_title").expect("artwork title");
    let group: adw::PreferencesGroup = builder.object("artwork_group").expect("artwork group");
    let slots_host: gtk::Box = builder.object("slots_host").expect("slots host");
    let slots_grid = artwork_ui::SlotGrid::new();
    slots_host.append(&slots_grid);
    let install: gtk::Button = builder.object("install_button").expect("install button");
    let add_another: gtk::Switch = builder.object("add_another").expect("add another");
    let add_another_label: gtk::Label = builder
        .object("add_another_label")
        .expect("add another label");

    page.set_title(&tr("Artwork"));
    artwork_title.set_title(&tr("Artwork"));
    group.set_title(name);
    group.set_description(Some(&tr(
        "These images will be used for the game in your Steam library. Click an artwork to change its variant.",
    )));
    install.set_label(&tr("Create Shortcut"));
    let install_busy = ui_common::BusyButton::new(&install);
    add_another_label.set_label(&tr("Add another"));
    // The switch is a preference, not a per-page flag: the next add starts with
    // whatever the user chose last time, across runs as well. Connect before
    // setting the state so the value is written whenever the page opens too.
    add_another.connect_state_set(|_, active| {
        let _ =
            nonsteam_core::config::write_config("add-another", if active { "1\n" } else { "0\n" });
        glib::Propagation::Proceed
    });
    add_another.set_active(nonsteam_core::config::read_text("add-another").as_deref() == Some("1"));
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_ADD_ANOTHER").is_some() {
        add_another.set_active(true);
    }
    let pending_install = Rc::new(Cell::new(false));

    // A click on Create Shortcut that lands while the page is still sliding in
    // is dropped: the navigation view puts a shield over its pages for the
    // whole transition, so the press never reaches the button. The footer
    // button shares the corner Continue was just clicked in, so a quick
    // second click right after Continue fell into that window and the button
    // looked dead until the next click. Catch presses on the navigation view
    // in the capture phase while the page is showing and, when the press is
    // on the button as it is drawn at that moment, run its action.
    let page_showing = Rc::new(Cell::new(false));
    {
        let page_showing = page_showing.clone();
        page.connect_showing(move |_| page_showing.set(true));
    }
    {
        let page_showing = page_showing.clone();
        page.connect_shown(move |_| page_showing.set(false));
    }
    let transition_click = gtk::GestureClick::new();
    transition_click.set_button(gdk::BUTTON_PRIMARY);
    transition_click.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let page_showing = page_showing.clone();
        let install = install.clone();
        let navigation_weak = navigation.downgrade();
        transition_click.connect_pressed(move |gesture, _, x, y| {
            if !page_showing.get() {
                return;
            }
            let Some(navigation) = navigation_weak.upgrade() else {
                return;
            };
            let inside = install.compute_bounds(&navigation).is_some_and(|bounds| {
                x >= f64::from(bounds.x())
                    && x < f64::from(bounds.x() + bounds.width())
                    && y >= f64::from(bounds.y())
                    && y < f64::from(bounds.y() + bounds.height())
            });
            #[cfg(debug_assertions)]
            crate::flow_keys::trace(&format!(
                "TRANSITION-PRESS x={x:.0} y={y:.0} inside={inside}"
            ));
            if inside {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                install.emit_clicked();
            }
        });
    }
    navigation.add_controller(transition_click.clone());
    {
        let navigation_weak = navigation.downgrade();
        page.connect_destroy(move |_| {
            if let Some(navigation) = navigation_weak.upgrade() {
                navigation.remove_controller(&transition_click);
            }
        });
    }

    // The cards wrap to the width the sheet actually gets: at a full-size
    // dialog that is the designed three columns, in a bottom-sheet breakout
    // in a narrow window it is two or one instead of a clipped third column.
    // Adw.WrapBox centers every line itself and lays children out at their
    // natural size (the SlotCard pins 190x210), so no row re-chunking or
    // width polling is needed and resizing the window cannot move cards out
    // from under a click.
    let slot_cards: Rc<RefCell<Vec<gtk::Button>>> = Rc::new(RefCell::new(Vec::new()));
    crate::flow_keys::install_grid_arrow_keys(&slots_grid, slot_cards.clone());
    let focus_slot_card = {
        let slot_cards = slot_cards.clone();
        let install = install.clone();
        let keys: Vec<String> = artwork_ui::slot_specs()
            .iter()
            .map(|spec| spec.key.to_string())
            .collect();
        Rc::new(move |chosen_key: &str, advance: bool| {
            let cards = slot_cards.borrow();
            let index = keys.iter().position(|key| key == chosen_key);
            let target: Option<gtk::Widget> = if advance {
                index
                    .and_then(|index| cards.get(index + 1))
                    .map(|card| card.clone().upcast())
                    .or_else(|| Some(install.clone().upcast()))
            } else {
                index
                    .and_then(|index| cards.get(index))
                    .map(|card| card.clone().upcast())
            };
            drop(cards);
            if let Some(target) = target {
                let label = if advance { "next slot" } else { "same slot" };
                crate::flow_keys::focus_when_ready(target, label);
            }
        })
    };
    let focus_first_slot = {
        let slot_cards = slot_cards.clone();
        Rc::new(move || {
            if let Some(card) = slot_cards.borrow().first().cloned() {
                crate::flow_keys::focus_when_ready(card.upcast(), "first slot");
            }
        })
    };

    let choices = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
    let catalog = Rc::new(RefCell::new(None::<ArtworkCatalog>));
    let holder: RebuildHolder = Rc::new(RefCell::new(None));
    let card_handles: Rc<RefCell<Vec<artwork_ui::SlotCard>>> = Rc::new(RefCell::new(Vec::new()));
    let rebuild: Rebuild = {
        let choices = choices.clone();
        let catalog = catalog.clone();
        let holder = holder.clone();
        let parent = parent.clone();
        let navigation = navigation.clone();
        let slots_grid = slots_grid.clone();
        let slot_cards = slot_cards.clone();
        let focus_slot_card = focus_slot_card.clone();
        let card_handles = card_handles.clone();
        Rc::new(move || {
            let catalog_value = catalog.borrow().clone();
            {
                let mut handles = card_handles.borrow_mut();
                if handles.is_empty() {
                    // Build the cards once, with a spinner in the well, and
                    // from then on only swap each card's picture: rebuilding
                    // them on every catalog answer or pick would remove the
                    // widget that holds keyboard focus, dropping focus out of
                    // the sheet and taking its Escape shortcut with it.
                    for spec in artwork_ui::slot_specs().iter() {
                        let key = spec.key.to_string();
                        let catalog_for_card = catalog.clone();
                        let choices_for_card = choices.clone();
                        let holder_for_card = holder.clone();
                        let parent_for_card = parent.clone();
                        let focus_for_card = focus_slot_card.clone();
                        let slot_index = artwork_ui::slot_specs()
                            .iter()
                            .position(|candidate| candidate.key == spec.key)
                            .unwrap_or(0);
                        let handles_for_preview = card_handles.clone();
                        let card = artwork_ui::slot_card(spec.key, {
                            let key = key.clone();
                            let catalog = catalog_for_card;
                            let choices = choices_for_card;
                            let holder = holder_for_card;
                            let parent = parent_for_card;
                            let navigation = navigation.clone();
                            let focus_slot_card = focus_for_card;
                            let handles = handles_for_preview;
                            move || {
                                let Some(catalog_value) = catalog.borrow().clone() else {
                                    return;
                                };
                                let current = choices
                                    .borrow()
                                    .get(&key)
                                    .map(|url| artwork_ui::PickerCurrent::from_url(url));
                                let holder_for_pick = holder.clone();
                                let choices_for_pick = choices.clone();
                                let key_for_pick = key.clone();
                                let picked = Rc::new(Cell::new(false));
                                let picked_for_pick = picked.clone();
                                let on_pick: Rc<dyn Fn(String)> = Rc::new(move |url| {
                                    picked_for_pick.set(true);
                                    choices_for_pick
                                        .borrow_mut()
                                        .insert(key_for_pick.clone(), url);
                                    if let Some(rebuild) = holder_for_pick.borrow().clone() {
                                        rebuild();
                                    }
                                });
                                // Live-preview browsed variants on this
                                // slot's card in the background artwork page;
                                // a cancelled preview restores the confirmed
                                // artwork through this same callback.
                                let on_preview_change: artwork_ui::PreviewChangeFn = {
                                    let handles = handles.clone();
                                    let catalog = catalog.clone();
                                    let choices = choices.clone();
                                    Rc::new(move |preview_url| {
                                        if let Some(card) =
                                            handles.borrow().get(slot_index).cloned()
                                        {
                                            match &preview_url {
                                                Some((thumb, full)) => {
                                                    card.show_preview(thumb, full)
                                                }
                                                None => card.show(
                                                    catalog.borrow().as_ref(),
                                                    &choices.borrow(),
                                                ),
                                            }
                                        }
                                    })
                                };
                                let picker = artwork_ui::open_picker_page(
                                    &navigation,
                                    &parent,
                                    &key,
                                    Some(&catalog_value),
                                    current,
                                    on_pick,
                                    on_preview_change,
                                    true,
                                );
                                let picker_page = picker.page();
                                let focus_slot_card = focus_slot_card.clone();
                                let key_for_close = key.clone();
                                picker_page.connect_hidden(move |_| {
                                    focus_slot_card(&key_for_close, picked.get());
                                });
                            }
                        });
                        handles.push(card);
                    }
                    let buttons: Vec<gtk::Button> =
                        handles.iter().map(|card| card.button()).collect();
                    *slot_cards.borrow_mut() = buttons.clone();
                    for button in &buttons {
                        slots_grid.add_card(button);
                    }
                } else {
                    for card in handles.iter() {
                        card.show(catalog_value.as_ref(), &choices.borrow());
                    }
                }
            }
            ui_common::fit_dialog_to_content_later(&parent);
        })
    };
    *holder.borrow_mut() = Some(rebuild.clone());
    // Draw the cards straight away, before the catalog answers: each slot keeps
    // its final size with a spinner in the well, so the page has a visible
    // loading state and the sheet never collapses into an empty strip.
    rebuild();

    let load_name = name.to_string();
    let load_selected = selected.clone();
    let load_pick = load_selected.as_ref().map(|item| artwork_ui::MatchPick {
        id: item.id,
        source: item.source,
    });
    // Only a Steam result is a Steam match: a SteamGridDB pick has no Steam
    // appid to store, and writing its game id into the Steam match would make
    // the Edit sheet resolve to the wrong game.
    let selected_steam_for_click = selected
        .as_ref()
        .filter(|item| item.source == artwork::MatchSource::Steam)
        .map(|item| item.id);
    let catalog_for_load = catalog.clone();
    let choices_for_load = choices.clone();
    let rebuild_for_load = rebuild.clone();
    let install_busy_for_load = install_busy.clone();
    let install_for_load = install.clone();
    let pending_for_load = pending_install.clone();
    let toast_for_load = toast_overlay.clone();
    let focus_first_slot_for_load = focus_first_slot.clone();
    #[allow(unused_variables)]
    let parent_for_load = parent.clone();
    ui_common::run_async(
        move || {
            // The wizard always decides the Steam match here: the chosen
            // card is explicit and wins over any name lookup, and no pick
            // (no close match or an unresolved ambiguity) means no Steam
            // match instead of a silent guess by name.
            match load_pick {
                Some(pick) => artwork_ui::load_catalog_for_pick(&load_name, pick),
                // No pick: no Steam match either, so only the name decides
                // and the artwork comes from SteamGridDB.
                None => artwork_ui::load_catalog(&load_name, None, true),
            }
        },
        move |result| {
            let catalog_value = match result {
                Ok(value) => value,
                Err(error) => {
                    ui_common::toast(
                        &toast_for_load,
                        &tr_args("Could not load the artwork: {error}", &[("error", &error)]),
                    );
                    ArtworkCatalog::default()
                }
            };
            {
                // No Steam official artwork means the first SteamGridDB
                // asset is the default, so a game without a Steam page still
                // shows and installs artwork without opening every picker.
                let mut choices = choices_for_load.borrow_mut();
                artwork_ui::seed_default_choices(&catalog_value, &mut choices);
            }
            *catalog_for_load.borrow_mut() = Some(catalog_value);
            rebuild_for_load();
            install_for_load.set_sensitive(true);
            if pending_for_load.replace(false) {
                // A first click while the artwork was still loading must not
                // be lost: run the install now that the catalog is ready. The
                // button carried the spinner while waiting, so the click
                // visibly registered from the first press.
                install_busy_for_load.set_busy(false);
                install_for_load.emit_clicked();
                return;
            }
            focus_first_slot_for_load();
            #[cfg(debug_assertions)]
            if std::env::var_os("NONSTEAM_TEST_INSTALL").is_some() {
                let install = install_for_load.clone();
                glib::timeout_add_seconds_local_once(2, move || {
                    install.emit_clicked();
                });
            }
            #[cfg(debug_assertions)]
            if std::env::var_os("NONSTEAM_TEST_PICKER").is_some() {
                let parent = parent_for_load.clone();
                let catalog_value = catalog_for_load.borrow().clone().unwrap_or_default();
                glib::timeout_add_seconds_local_once(1, move || {
                    let on_pick: Rc<dyn Fn(String)> = Rc::new(|_| {});
                    let _ = artwork_ui::open_picker_dialog(
                        &parent,
                        "portrait",
                        Some(&catalog_value),
                        None,
                        on_pick,
                        Rc::new(|_| {}),
                    );
                });
            }
        },
    );

    let choices_for_click = choices.clone();
    let catalog_for_click = catalog.clone();
    let add_another_for_click = add_another.clone();
    let dialog_for_click = parent.clone();
    let exe_for_click = exe_path.clone();
    let name_for_click = name.to_string();
    let refs_for_click = refs.clone();
    let add_toast_for_click = toast_overlay.clone();
    let navigation_for_install = navigation.clone();
    let reset_form_for_click = reset_form.clone();
    let pending_install_for_click = pending_install.clone();
    let install_busy_for_pending = install_busy.clone();
    install.connect_clicked(move |_| {
        if paths::steam_running() && !live_artwork::enabled() {
            crate::toast_enable_live(
                &refs_for_click,
                &add_toast_for_click,
                Some(&dialog_for_click),
                &tr("Steam is running. Close it first or enable live artwork in Preferences."),
            );
            return;
        }
        let Some(catalog_value) = catalog_for_click.borrow().clone() else {
            // Artwork is still loading: remember the click and let the load
            // completion run it instead of silently dropping the first press.
            // The spinning button shows that the click registered and waits
            // for the artwork instead of looking dead.
            pending_install_for_click.set(true);
            install_busy_for_pending.set_busy(true);
            return;
        };
        let choices = choices_for_click.borrow().clone();
        let name = name_for_click.clone();
        let name_for_error = name.clone();
        let refs = refs_for_click.clone();
        let dialog = dialog_for_click.clone();
        let add_another = add_another_for_click.clone();
        let exe = exe_for_click.clone();
        let busy_for_click = install_busy.clone();
        let busy_for_cb = install_busy.clone();
        let add_toast_for_cb = add_toast_for_click.clone();
        let navigation_for_install = navigation_for_install.clone();
        let reset_form_for_click = reset_form_for_click.clone();
        busy_for_click.set_busy(true);
        add_another_for_click.set_sensitive(false);
        ui_common::run_async(
            move || -> Result<String, String> {
                #[cfg(debug_assertions)]
                let timing = std::time::Instant::now();
                #[cfg(debug_assertions)]
                timing_mark(&timing, &format!("=== add {name}"));
                let root = paths::steam_root().ok_or_else(|| tr("Steam installation not found"))?;
                let user = paths::active_user(&root, None);
                let path = exe.ok_or_else(|| tr("Choose an executable first."))?;
                let exe = path.to_string_lossy().into_owned();
                let config = paths::config_dir(&root, user.as_deref())
                    .ok_or_else(|| tr("No Steam user config found"))?;
                let grid = paths::grid_dir(&config);
                let shortcuts_path = config.join("shortcuts.vdf");
                let steam_running = paths::steam_running();
                #[cfg(debug_assertions)]
                timing_mark(
                    &timing,
                    if steam_running {
                        "steam running"
                    } else {
                        "steam closed"
                    },
                );
                let appid = if steam_running {
                    // Steam keeps the shortcut list in memory and rewrites
                    // shortcuts.vdf from it, so writing the file while Steam
                    // is open only makes the app see a shortcut Steam drops
                    // again. Add it through Steam's own live API instead.
                    if !live_artwork::enabled() {
                        return Err(tr(
                            "Steam is running. Close it first or enable live artwork in Preferences.",
                        ));
                    }
                    if !live_artwork::probe() {
                        return Err(tr(
                            "Steam is running without live artwork. Restart Steam once or close it first.",
                        ));
                    }
                    let existing = steam::read_shortcuts(&shortcuts_path)
                        .map(|entries| steam::duplicate_shortcut_appids(&entries, &exe, &name))
                        .unwrap_or_default();
                    if let Some((keep, extras)) = existing.split_first() {
                        // Steam's AddShortcut always allocates a fresh app id.
                        // Reuse the matching shortcut and remove duplicates
                        // left by earlier live adds instead of stacking copies.
                        for duplicate in extras {
                            let _ = live_artwork::remove_shortcut_live(*duplicate);
                        }
                        *keep
                    } else {
                        let start_dir = path
                            .parent()
                            .map(|parent| parent.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        live_artwork::add_shortcut_live(&name, &exe, &start_dir, "")
                            .map_err(|error| error.to_string())?
                    }
                } else {
                    let result =
                        steam::apply_game_with_check(&root, user.as_deref(), &exe, &name, "", true)
                            .map_err(|error| error.to_string())?;
                    result.appid
                };
                #[cfg(debug_assertions)]
                timing_mark(&timing, "shortcut ready");
                let _ = paths::ensure_dir(&grid);
                // Keep the Steam match on the shortcut so the editor resolves
                // the same artwork later instead of guessing again from the
                // name. None clears an old entry for a reused appid. The
                // wizard's selected match is also recorded as an explicit
                // override, which wins over name lookups in Edit.
                let _ = steam::set_store_appid(appid, catalog_value.store_id);
                let _ = steam::set_match_override(appid, selected_steam_for_click);
                let results = artwork::build_assets(
                    &catalog_value.art,
                    appid,
                    &grid,
                    catalog_value.store_id,
                    &choices,
                    None,
                    Some(&catalog_value.native),
                    true,
                );
                artwork::remember_artwork_tags(appid, &results, &choices);
                #[cfg(debug_assertions)]
                timing_mark(&timing, "artwork files written");
                let failures: Vec<String> = results
                    .iter()
                    .filter(|result| result.path.is_none() && !result.error.is_empty())
                    .map(|result| format!("{}: {}", result.key, result.error))
                    .collect();
                if !failures.is_empty() {
                    artwork::generate_placeholder_art(&name, appid, &grid);
                }
                if steam_running {
                    // Steam persists the new shortcut to shortcuts.vdf right
                    // after AddShortcut; wait for that flush so the library
                    // refresh below sees the card.
                    for _ in 0..30 {
                        if let Ok(entries) = steam::read_shortcuts(&shortcuts_path)
                            && entries.iter().any(|(id, _)| *id == appid)
                        {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    #[cfg(debug_assertions)]
                    timing_mark(&timing, "vdf flushed");
                    let _ = live_artwork::apply_all_installed(appid, &grid);
                    #[cfg(debug_assertions)]
                    timing_mark(&timing, "live artwork applied");
                } else {
                    let _ = steam::update_shortcut_icon(
                        appid,
                        &grid.join(format!("{appid}_icon.png")),
                    );
                }
                #[cfg(debug_assertions)]
                timing_mark(&timing, "done");
                Ok(tr_args(
                    "Added {name} to your library.",
                    &[("name", &name)],
                ))
            },
            move |result| match result {
                Ok(message) => {
                    #[cfg(debug_assertions)]
                    let refresh_timing = std::time::Instant::now();
                    library::refresh(&refs);
                    #[cfg(debug_assertions)]
                    timing_mark(&refresh_timing, "library refreshed");
                    if add_another.is_active() {
                        crate::toast_in_context(&refs, &message);
                        navigation_for_install.pop_to_tag("add-select");
                        reset_form_for_click();
                        busy_for_cb.set_busy(false);
                        add_another.set_sensitive(true);
                    } else {
                        dialog.close();
                        ui_common::toast(&refs.toast, &message);
                    }
                }
                Err(error) => {
                    if error
                        == tr("Steam is running. Close it first or enable live artwork in Preferences.")
                    {
                        if crate::dialog_open("add") {
                            crate::toast_enable_live(
                                &refs,
                                &add_toast_for_cb,
                                Some(&dialog),
                                &error,
                            );
                        } else {
                            crate::toast_enable_live(&refs, &refs.toast, None, &error);
                        }
                    } else {
                        crate::toast_in_context(
                            &refs,
                            &tr_args(
                                "Couldn't add {name}: {error}",
                                &[("name", &name_for_error), ("error", &error)],
                            ),
                        );
                    }
                    busy_for_cb.set_busy(false);
                    add_another.set_sensitive(true);
                }
            },
        );
    });

    page
}

/// Debug-only phase timing for the Add install, appended to
/// `nsg-timing.log` in the user cache dir when NONSTEAM_TEST_TIMING is set.
/// It finds which step of a live add is slow without a profiler.
#[cfg(debug_assertions)]
fn timing_mark(start: &std::time::Instant, phase: &str) {
    if std::env::var_os("NONSTEAM_TEST_TIMING").is_none() {
        return;
    }
    use std::io::Write as _;
    let path = glib::user_cache_dir().join("nsg-timing.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{phase}: {} ms", start.elapsed().as_millis());
    }
}

/// Fetch the matched game's official portrait for one match card and show it
/// there, or the shared placeholder when there is no picture. Steam results
/// use the Steam CDN portrait, SteamGridDB results their portrait grid asset,
/// so a game that is not on Steam still gets a picture. Every card of one
/// result set shares `token`, so a slow answer for an older search cannot
/// paint over the cards of a newer one.
fn load_match_art(
    card: &crate::art_card::ArtCard,
    item: &artwork::SearchResult,
    generation: Rc<Cell<u64>>,
    token: u64,
) {
    let card_for_url = card.clone();
    let item_for_url = item.clone();
    let name_for_url = item.card_label();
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
            let card_for_texture = card_for_url.clone();
            let name_for_texture = name_for_url.clone();
            let generation_for_texture = generation.clone();
            ui_common::load_texture_async(url, move |texture| {
                if generation_for_texture.get() != token {
                    return;
                }
                match texture {
                    Some(texture) => card_for_texture.show_texture(Some(&texture)),
                    None => card_for_texture.show_placeholder(&name_for_texture),
                }
            });
        },
    );
}
