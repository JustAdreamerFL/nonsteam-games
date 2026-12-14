use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{artwork, detection, paths, steam};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use crate::artwork_ui::{self, ArtworkCatalog};
use crate::i18n::{tr, tr_args};
use crate::ui_common;
use crate::{UiRefs, add_search, library, ui_builder};

type Rebuild = Rc<dyn Fn()>;
type RebuildHolder = Rc<RefCell<Option<Rebuild>>>;
type DisplayMatch = Rc<dyn Fn(artwork::SearchResult, &str, bool)>;

#[derive(Default, Clone)]
struct AddState {
    path: Option<PathBuf>,
    name: String,
    results: Vec<artwork::SearchResult>,
    selected: Option<artwork::SearchResult>,
    overridden: bool,
}

pub fn open_add_dialog(refs: &Rc<UiRefs>) {
    open_add_dialog_with(refs, None);
}

pub fn open_add_dialog_with(refs: &Rc<UiRefs>, initial_path: Option<PathBuf>) {
    let dialog_builder = ui_builder("add-dialog");
    let dialog: adw::Dialog = dialog_builder.object("add_dialog").expect("add dialog");
    let navigation: adw::NavigationView = dialog_builder.object("navigation").expect("navigation");
    let drop_overlay: gtk::Box = dialog_builder.object("drop_overlay").expect("drop overlay");
    let drop_title: gtk::Label = dialog_builder.object("drop_title").expect("drop title");
    let drop_subtitle: gtk::Label = dialog_builder
        .object("drop_subtitle")
        .expect("drop subtitle");

    let builder = ui_builder("add-select");
    let select_page: adw::NavigationPage = builder.object("select_page").expect("select page");
    let select_title: adw::WindowTitle = builder.object("select_title").expect("select title");
    let executable_group: adw::PreferencesGroup = builder
        .object("executable_group")
        .expect("executable group");
    let executable_row: adw::ActionRow = builder.object("executable_row").expect("executable row");
    let drop_hint: adw::ActionRow = builder.object("drop_hint").expect("drop hint");
    let choose_button: gtk::Button = builder.object("choose_button").expect("choose button");
    let name_row: adw::EntryRow = builder.object("name_row").expect("name row");
    let match_group: adw::PreferencesGroup = builder.object("match_group").expect("match group");
    let match_row: adw::ActionRow = builder.object("match_row").expect("match row");
    let change_match: gtk::Button = builder.object("change_match").expect("change match");
    let search_button: gtk::Button = builder.object("search_button").expect("search button");
    let appid_row: adw::EntryRow = builder.object("appid_row").expect("appid row");
    let use_appid: gtk::Button = builder.object("use_appid").expect("use appid");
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
    choose_button.set_label(&tr("Choose…"));
    drop_title.set_label(&tr("Drop the game .exe here"));
    drop_subtitle.set_label(&tr(
        "It will be used exactly like a file chosen with Choose….",
    ));
    name_row.set_title(&tr("Game name"));
    search_button.set_label(&tr("Search Steam"));
    appid_row.set_title(&tr("Steam app ID"));
    use_appid.set_label(&tr("Use"));
    continue_button.set_label(&tr("Continue"));
    match_group.set_title(&tr("Steam match"));
    match_row.set_title(&tr("Matching game"));
    match_row.set_subtitle(&tr("Search to find a match"));
    change_match.set_label(&tr("Change…"));
    change_match.set_visible(false);

    navigation.push(&select_page);
    navigation.connect_popped({
        let dialog = dialog.clone();
        move |_, _| {
            dialog.set_title(&tr("Add Game"));
            ui_common::release_height_floor(&dialog);
            ui_common::fit_dialog_to_content_later(&dialog);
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
        move |_| {
            ui_common::hold_dialog_height(&dialog);
            ui_common::fit_dialog_to_content_later(&dialog);
        }
    });

    let state = Rc::new(RefCell::new(AddState::default()));

    // Display one explicit match: a pick from the Steam search page or a
    // manually overridden Steam app ID.
    let display_match: DisplayMatch = {
        let state = state.clone();
        let match_row = match_row.clone();
        let match_group = match_group.clone();
        let change_match = change_match.clone();
        let appid_row = appid_row.clone();
        Rc::new(move |picked, subtitle, overridden| {
            appid_row.set_text(&picked.id.to_string());
            match_row.set_subtitle(&format!("{} · {}", picked.name, picked.id));
            change_match.set_visible(false);
            match_group.set_visible(true);
            match_group.set_description(Some(subtitle));
            let mut value = state.borrow_mut();
            value.results.clear();
            value.selected = Some(picked);
            value.overridden = overridden;
        })
    };

    // The quick automatic suggestion pass. The full store search lives on its
    // own page and is opened by the Search Steam button.
    let run_auto_search: Rc<dyn Fn()> = {
        let state = state.clone();
        let match_group = match_group.clone();
        let match_row = match_row.clone();
        let change_match = change_match.clone();
        let name_row = name_row.clone();
        let appid_row = appid_row.clone();
        // A spinner on the match row is the whole loading state: the subtitle
        // and the group description stay empty until the result lands, so
        // nothing on screen changes text (and re-measures) between the group
        // appearing and the match arriving. Everything that belongs to the
        // searching state is set synchronously before the fit below, so the
        // group, the app ID row and the spinner appear in the same frame.
        let search_spinner = ui_common::loading_spinner();
        let spinner_shown = Rc::new(Cell::new(false));
        #[cfg(debug_assertions)]
        let navigation = navigation.clone();
        let dialog = dialog.clone();
        Rc::new(move || {
            let term = name_row.text().trim().to_string();
            match_group.set_visible(true);
            appid_row.set_visible(true);
            change_match.set_visible(false);
            match_row.set_subtitle("");
            match_group.set_description(None);
            if term.is_empty() {
                if spinner_shown.get() {
                    match_row.remove(&search_spinner);
                    spinner_shown.set(false);
                }
                match_group.set_description(Some(&tr("Enter a game name first.")));
                ui_common::fit_dialog_to_content_later(&dialog);
                return;
            }
            if !spinner_shown.get() {
                match_row.add_prefix(&search_spinner);
                spinner_shown.set(true);
            }
            {
                let mut value = state.borrow_mut();
                value.results.clear();
                value.selected = None;
                value.overridden = false;
            }
            // Grow the sheet as soon as the match rows appear, so the dialog
            // does not stay at the empty-state height while Steam answers.
            ui_common::fit_dialog_to_content_later(&dialog);
            let state = state.clone();
            let match_group = match_group.clone();
            let match_row = match_row.clone();
            let change_match = change_match.clone();
            let appid_row = appid_row.clone();
            let search_spinner = search_spinner.clone();
            let spinner_shown = spinner_shown.clone();
            #[cfg(debug_assertions)]
            let navigation = navigation.clone();
            let dialog_for_done = dialog.clone();
            ui_common::run_async(
                move || artwork::steam_search(&term, 8, true),
                move |result| {
                    if spinner_shown.get() {
                        match_row.remove(&search_spinner);
                        spinner_shown.set(false);
                    }
                    match result {
                        Ok(results) if results.is_empty() => {
                            state.borrow_mut().results.clear();
                            state.borrow_mut().selected = None;
                            match_row.set_subtitle(&tr("No Steam match"));
                            change_match.set_visible(false);
                            match_group.set_description(Some(&tr(
                                "No Steam match. Generated artwork will be used. You can search Steam or enter an app ID.",
                            )));
                        }
                        Ok(results) => {
                            let first = results[0].clone();
                            appid_row.set_text(&first.id.to_string());
                            match_row.set_subtitle(&format!("{} · {}", first.name, first.id));
                            change_match.set_visible(results.len() > 1);
                            match_group.set_description(Some(&tr(
                                "Automatic suggestion. Use Change, Search Steam or the app ID to change it.",
                            )));
                            let mut value = state.borrow_mut();
                            value.selected = Some(first);
                            value.results = results;
                            drop(value);
                            #[cfg(debug_assertions)]
                            if std::env::var_os("NONSTEAM_TEST_OPEN_MATCH").is_some() {
                                let value = state.borrow();
                                let page = build_match_page(
                                    &value.results,
                                    value.selected.as_ref(),
                                    Rc::new(|_| {}),
                                );
                                navigation.push(&page);
                            }
                        }
                        Err(error) => {
                            state.borrow_mut().selected = None;
                            match_row.set_subtitle(&tr("Search failed"));
                            change_match.set_visible(false);
                            match_group.set_description(Some(&glib::markup_escape_text(&format!(
                                "{}: {error}",
                                tr("Search failed")
                            ))));
                        }
                    }
                    ui_common::fit_dialog_to_content_later(&dialog_for_done);
                },
            );
        })
    };

    let apply_path: Rc<dyn Fn(PathBuf)> = {
        let state = state.clone();
        let executable_row = executable_row.clone();
        let name_row = name_row.clone();
        let search_button = search_button.clone();
        let appid_row = appid_row.clone();
        let run_auto_search = run_auto_search.clone();
        Rc::new(move |path| {
            let detected = detection::detect_name(&path);
            executable_row.set_subtitle(&path.to_string_lossy());
            {
                let mut value = state.borrow_mut();
                value.path = Some(path);
                value.name = detected.clone();
                value.results.clear();
                value.selected = None;
                value.overridden = false;
            }
            name_row.set_sensitive(true);
            search_button.set_sensitive(true);
            appid_row.set_visible(true);
            name_row.set_text(&detected);
            run_auto_search();
        })
    };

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

    let open_search_page: Rc<dyn Fn()> = {
        let navigation = navigation.clone();
        let dialog = dialog.clone();
        let name_row = name_row.clone();
        let display_match = display_match.clone();
        Rc::new(move || {
            if navigation.visible_page_tag().as_deref() == Some("add-search") {
                return;
            }
            let query = name_row.text().trim().to_string();
            let navigation_for_pick = navigation.clone();
            let display_match = display_match.clone();
            let on_pick: Rc<dyn Fn(artwork::SearchResult)> = Rc::new(move |picked| {
                let subtitle = tr("Selected from Steam search.");
                display_match(picked, &subtitle, false);
                navigation_for_pick.pop();
            });
            let page = add_search::build_search_page(&dialog, &query, on_pick);
            dialog.set_title(&tr("Search Steam"));
            navigation.push(&page);
        })
    };
    search_button.connect_clicked({
        let open_search_page = open_search_page.clone();
        move |_| open_search_page()
    });

    change_match.connect_clicked({
        let navigation = navigation.clone();
        let state = state.clone();
        let match_row = match_row.clone();
        let match_group = match_group.clone();
        let appid_row = appid_row.clone();
        move |_| {
            let value = state.borrow();
            if value.results.len() < 2 {
                return;
            }
            let on_pick: Rc<dyn Fn(artwork::SearchResult)> = {
                let state = state.clone();
                let match_row = match_row.clone();
                let match_group = match_group.clone();
                let appid_row = appid_row.clone();
                let navigation = navigation.clone();
                Rc::new(move |picked| {
                    appid_row.set_text(&picked.id.to_string());
                    match_row.set_subtitle(&format!("{} · {}", picked.name, picked.id));
                    match_group.set_description(Some(&tr("Selected suggestion.")));
                    let mut value = state.borrow_mut();
                    value.selected = Some(picked);
                    value.overridden = false;
                    navigation.pop();
                })
            };
            let page = build_match_page(&value.results, value.selected.as_ref(), on_pick);
            navigation.push(&page);
        }
    });

    let apply_appid: Rc<dyn Fn()> = {
        let appid_row = appid_row.clone();
        let name_row = name_row.clone();
        let match_group = match_group.clone();
        let display_match = display_match.clone();
        let dialog = dialog.clone();
        Rc::new(move || {
            let raw = appid_row.text().trim().to_string();
            let Ok(id) = raw.parse::<u64>() else {
                match_group.set_description(Some(&tr("Enter a numeric Steam app ID.")));
                return;
            };
            if id == 0 {
                match_group.set_description(Some(&tr("Enter a numeric Steam app ID.")));
                return;
            }
            match_group.set_visible(true);
            // The previous result stays on screen while the lookup runs and
            // is replaced in one synchronous change when it lands; clearing
            // it here only shrank the sheet by the subtitle and description
            // lines and grew it back a moment later.
            // The group can appear here before any automatic suggestion ran,
            // so the sheet follows it the same way the search paths do.
            ui_common::fit_dialog_to_content_later(&dialog);
            let fallback_name = name_row.text().trim().to_string();
            let display_match = display_match.clone();
            let match_group = match_group.clone();
            let dialog_for_done = dialog.clone();
            ui_common::run_async(
                move || artwork::app_details(id),
                move |details| {
                    let picked = details.unwrap_or_else(|| artwork::SearchResult {
                        id,
                        name: if fallback_name.is_empty() {
                            id.to_string()
                        } else {
                            fallback_name
                        },
                        tiny_image: String::new(),
                        kind: "game".to_string(),
                    });
                    let subtitle = tr("Overridden by Steam app ID.");
                    display_match(picked, &subtitle, true);
                    match_group.set_description(Some(&tr(
                        "Matching game overridden by the Steam app ID.",
                    )));
                    ui_common::fit_dialog_to_content_later(&dialog_for_done);
                },
            );
        })
    };

    use_appid.connect_clicked({
        let apply_appid = apply_appid.clone();
        move |_| apply_appid()
    });

    appid_row.connect_apply({
        let apply_appid = apply_appid.clone();
        move |_| apply_appid()
    });

    // Enter in the app ID field applies it, like the Use button. The apply
    // signal does not fire on Enter in this build (same as the name field
    // below), so Return is caught in the capture phase on the row; the
    // apply button click still arrives through the signal above.
    let appid_keys = gtk::EventControllerKey::new();
    appid_keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let apply_appid_for_keys = apply_appid.clone();
    appid_keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
            apply_appid_for_keys();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    appid_row.add_controller(appid_keys.clone());

    appid_row.connect_changed({
        let state = state.clone();
        let match_group = match_group.clone();
        move |row| {
            let value = state.borrow();
            let Some(selected) = value.selected.as_ref() else {
                return;
            };
            let text = row.text().trim().to_string();
            if text != selected.id.to_string() {
                match_group.set_description(Some(&tr("App ID changed. Press Use to override.")));
            } else if value.overridden {
                match_group.set_description(Some(&tr("Overridden by Steam app ID.")));
            }
        }
    });

    name_row.connect_changed({
        let continue_button = continue_button.clone();
        let state = state.clone();
        move |row| {
            let ready = state.borrow().path.is_some() && !row.text().trim().is_empty();
            continue_button.set_sensitive(ready);
        }
    });

    // Enter in the name field opens the Steam search with the typed text,
    // like the Search Steam button. AdwEntryRow's apply signal does not fire
    // on Enter in this build (verified in the Flatpak rig: the handler is
    // never called), so the Return key is caught in the capture phase on the
    // row instead, before the entry below it can consume it. Capture also
    // guarantees the apply signal cannot fire second and push twice; the
    // guard in open_search_page covers any other double path.
    let name_keys = gtk::EventControllerKey::new();
    name_keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let open_search_page_for_keys = open_search_page.clone();
    name_keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
            open_search_page_for_keys();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    name_row.add_controller(name_keys.clone());

    // A finished add with Add another on returns here. Clear the previous game
    // so the next one starts from an empty form instead of looking unfinished.
    let reset_form: Rc<dyn Fn()> = {
        let state = state.clone();
        let executable_row = executable_row.clone();
        let name_row = name_row.clone();
        let search_button = search_button.clone();
        let continue_button = continue_button.clone();
        let match_group = match_group.clone();
        let match_row = match_row.clone();
        let change_match = change_match.clone();
        let appid_row = appid_row.clone();
        Rc::new(move || {
            executable_row.set_subtitle(&tr("Choose the game executable first."));
            name_row.set_text("");
            name_row.set_sensitive(false);
            search_button.set_sensitive(false);
            continue_button.set_sensitive(false);
            match_group.set_visible(false);
            match_row.set_subtitle(&tr("Search to find a match"));
            change_match.set_visible(false);
            appid_row.set_text("");
            appid_row.set_visible(false);
            let mut value = state.borrow_mut();
            value.path = None;
            value.name.clear();
            value.results.clear();
            value.selected = None;
            value.overridden = false;
        })
    };

    continue_button.connect_clicked({
        let dialog = dialog.clone();
        let navigation = navigation.clone();
        let state = state.clone();
        let name_row = name_row.clone();
        let refs = refs.clone();
        move |_| {
            let value = state.borrow().clone();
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
            );
            dialog.set_title(&tr("Artwork"));
            navigation.push(&review);
        }
    });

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

    // Drag and drop: the whole sheet is the drop area, on every page of the
    // navigation. The overlay layer covers the content while a drag hovers.
    // One drop area for the whole sheet, on every page of the navigation.
    if let Some(root) = dialog.child() {
        install_drop_targets(&root, &apply_path, &drop_overlay, false);
    }
    // Once the overlay covers the sheet it owns the drop, so a file released
    // over an entry cannot be pasted into it as text.
    install_drop_targets(&drop_overlay, &apply_path, &drop_overlay, true);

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
                    let page = add_search::build_search_page(&dialog, &query, Rc::new(|_| {}));
                    dialog.set_title(&tr("Search Steam"));
                    navigation.push(&page);
                });
            }
        }
    }

    crate::present_dialog("add", &dialog, &refs.window);
    // Pin the opening page too, like every other dialog that fits. Without
    // this the select page keeps libadwaita's own natural height, which can
    // come up a few pixels short against its scroller and shows a scrollbar
    // on hover over content that visibly fits.
    ui_common::fit_dialog_to_content_later(&dialog);
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_SHOW_DROP").is_some() {
        let overlay = drop_overlay.clone();
        glib::timeout_add_seconds_local_once(2, move || overlay.set_visible(true));
    }
}

fn build_review_page(
    refs: &Rc<UiRefs>,
    parent: &adw::Dialog,
    navigation: &adw::NavigationView,
    name: &str,
    selected: Option<artwork::SearchResult>,
    exe_path: Option<PathBuf>,
    reset_form: Rc<dyn Fn()>,
) -> adw::NavigationPage {
    let builder = ui_builder("add-artwork");
    let page: adw::NavigationPage = builder.object("artwork_page").expect("artwork page");
    let artwork_title: adw::WindowTitle = builder.object("artwork_title").expect("artwork title");
    let group: adw::PreferencesGroup = builder.object("artwork_group").expect("artwork group");
    let slots_grid: gtk::Grid = builder.object("slots_grid").expect("slots grid");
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
    install.set_sensitive(false);

    // The cards wrap to the width the sheet actually gets: at a full-size
    // dialog that is the designed three columns, in a bottom-sheet breakout
    // in a narrow window it is two or one instead of a clipped third column.
    let slot_cards: Rc<RefCell<Vec<gtk::Button>>> = Rc::new(RefCell::new(Vec::new()));
    let slot_columns = Rc::new(Cell::new(artwork_ui::initial_slots_columns(parent)));
    artwork_ui::wire_slots_reflow(
        &slots_grid,
        parent,
        slot_cards.clone(),
        slot_columns.clone(),
    );

    let choices = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
    let catalog = Rc::new(RefCell::new(None::<ArtworkCatalog>));
    let holder: RebuildHolder = Rc::new(RefCell::new(None));
    let rebuild: Rebuild = {
        let choices = choices.clone();
        let catalog = catalog.clone();
        let holder = holder.clone();
        let parent = parent.clone();
        let slots_grid = slots_grid.clone();
        let slot_cards = slot_cards.clone();
        let slot_columns = slot_columns.clone();
        Rc::new(move || {
            while let Some(child) = slots_grid.first_child() {
                slots_grid.remove(&child);
            }
            let catalog_value = catalog.borrow().clone();
            let mut built = Vec::new();
            for spec in artwork_ui::slot_specs().iter() {
                let key = spec.key.to_string();
                let catalog_for_card = catalog_value.clone();
                let choices_for_card = choices.clone();
                let holder_for_card = holder.clone();
                let parent_for_card = parent.clone();
                let card =
                    artwork_ui::slot_card(catalog_value.as_ref(), &choices.borrow(), &key, {
                        let key = key.clone();
                        let catalog = catalog_for_card.clone();
                        let choices = choices_for_card.clone();
                        let holder = holder_for_card.clone();
                        let parent = parent_for_card.clone();
                        move || {
                            let current = choices.borrow().get(&key).cloned();
                            let holder_for_pick = holder.clone();
                            let choices_for_pick = choices.clone();
                            let key_for_pick = key.clone();
                            let on_pick: Rc<dyn Fn(String)> = Rc::new(move |url| {
                                choices_for_pick
                                    .borrow_mut()
                                    .insert(key_for_pick.clone(), url);
                                if let Some(rebuild) = holder_for_pick.borrow().clone() {
                                    rebuild();
                                }
                            });
                            let Some(catalog) = catalog.as_ref() else {
                                return;
                            };
                            artwork_ui::open_picker_dialog(
                                &parent,
                                &key,
                                catalog,
                                current.as_deref(),
                                on_pick,
                            );
                        }
                    });
                built.push(card);
            }
            *slot_cards.borrow_mut() = built.clone();
            artwork_ui::attach_slot_cards(&slots_grid, &built, slot_columns.get());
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
    let catalog_for_load = catalog.clone();
    let rebuild_for_load = rebuild.clone();
    let install_for_load = install.clone();
    let toast_for_load = refs.toast.clone();
    #[allow(unused_variables)]
    let parent_for_load = parent.clone();
    ui_common::run_async(
        move || {
            let store_id = load_selected.as_ref().map(|item| item.id);
            artwork_ui::load_catalog(&load_name, store_id)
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
            *catalog_for_load.borrow_mut() = Some(catalog_value);
            rebuild_for_load();
            install_for_load.set_sensitive(true);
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
                    artwork_ui::open_picker_dialog(
                        &parent,
                        "portrait",
                        &catalog_value,
                        None,
                        on_pick,
                    );
                });
            }
        },
    );

    let install_for_click = install.clone();
    let choices_for_click = choices.clone();
    let catalog_for_click = catalog.clone();
    let add_another_for_click = add_another.clone();
    let dialog_for_click = parent.clone();
    let exe_for_click = exe_path.clone();
    let name_for_click = name.to_string();
    let refs_for_click = refs.clone();
    let navigation_for_install = navigation.clone();
    let reset_form_for_click = reset_form.clone();
    install.connect_clicked(move |_| {
        let Some(catalog_value) = catalog_for_click.borrow().clone() else {
            return;
        };
        let choices = choices_for_click.borrow().clone();
        let name = name_for_click.clone();
        let refs = refs_for_click.clone();
        let dialog = dialog_for_click.clone();
        let add_another = add_another_for_click.clone();
        let exe = exe_for_click.clone();
        let install_for_cb = install_for_click.clone();
        let navigation_for_install = navigation_for_install.clone();
        let reset_form_for_click = reset_form_for_click.clone();
        install_for_click.set_sensitive(false);
        // Show what is happening: a spinner in the button while the shortcut
        // and its artwork are written, instead of a silent disabled button.
        // The label under it stays the button's own, so nothing about the
        // footer's height changes and no new string is needed.
        let busy_spinner = ui_common::loading_spinner();
        let busy_caption = gtk::Label::new(install_for_click.label().as_deref());
        let busy_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        busy_box.append(&busy_spinner);
        busy_box.append(&busy_caption);
        install_for_click.set_child(Some(&busy_box));
        add_another_for_click.set_sensitive(false);
        ui_common::run_async(
            move || -> Result<String, String> {
                let root = paths::steam_root().ok_or_else(|| tr("Steam installation not found"))?;
                let user = paths::active_user(&root, None);
                let path = exe.ok_or_else(|| tr("Choose an executable first."))?;
                let exe = path.to_string_lossy().into_owned();
                let result =
                    steam::apply_game_with_check(&root, user.as_deref(), &exe, &name, "", true)
                        .map_err(|error| error.to_string())?;
                let results = artwork::build_assets(
                    &catalog_value.art,
                    result.appid,
                    &result.grid_dir,
                    catalog_value.store_id,
                    &choices,
                    None,
                    Some(&catalog_value.native),
                    true,
                );
                let failures: Vec<String> = results
                    .iter()
                    .filter(|result| result.path.is_none() && !result.error.is_empty())
                    .map(|result| format!("{}: {}", result.key, result.error))
                    .collect();
                if !failures.is_empty() {
                    artwork::generate_placeholder_art(&name, result.appid, &result.grid_dir);
                }
                let _ = steam::update_shortcut_icon(
                    result.appid,
                    &result.grid_dir.join(format!("{}_icon.png", result.appid)),
                );
                Ok(format!(
                    "Installed {name} (appid {}). Restart Steam to see it in your library.",
                    result.appid
                ))
            },
            move |result| match result {
                Ok(message) => {
                    ui_common::toast(&refs.toast, &message);
                    library::refresh(&refs);
                    if add_another.is_active() {
                        navigation_for_install.pop_to_tag("add-select");
                        reset_form_for_click();
                        install_for_cb.set_label(&tr("Create Shortcut"));
                        install_for_cb.set_sensitive(true);
                        add_another.set_sensitive(true);
                    } else {
                        dialog.close();
                    }
                }
                Err(error) => {
                    ui_common::toast(
                        &refs.toast,
                        &tr_args("Install failed: {error}", &[("error", &error)]),
                    );
                    install_for_cb.set_label(&tr("Create Shortcut"));
                    install_for_cb.set_sensitive(true);
                    add_another.set_sensitive(true);
                }
            },
        );
    });

    page
}

fn build_match_page(
    results: &[artwork::SearchResult],
    selected: Option<&artwork::SearchResult>,
    on_pick: Rc<dyn Fn(artwork::SearchResult)>,
) -> adw::NavigationPage {
    let page = adw::NavigationPage::builder()
        .title(tr("Matching game"))
        .tag("add-match")
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(&tr("Matching game"), "")));
    toolbar.add_top_bar(&header);
    let prefs_page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title(tr("Matching game"))
        .description(tr("Pick the game that matches your executable."))
        .build();
    for item in results {
        let row = adw::ActionRow::builder()
            .title(&item.name)
            .subtitle(format!("{} {}", tr("Steam app ID"), item.id))
            .activatable(true)
            .build();
        row.set_title_lines(2);
        if !item.tiny_image.is_empty() {
            let image = gtk::Image::new();
            image.set_pixel_size(32);
            image.set_size_request(32, 32);
            row.add_prefix(&image);
            ui_common::load_texture_async(item.tiny_image.clone(), move |texture| {
                if let Some(texture) = texture {
                    image.set_paintable(Some(&texture));
                }
            });
        }
        if selected.is_some_and(|choice| choice.id == item.id) {
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            check.add_css_class("accent");
            row.add_suffix(&check);
        }
        let item = item.clone();
        let on_pick = on_pick.clone();
        row.connect_activated(move |_| on_pick(item.clone()));
        group.add(&row);
    }
    prefs_page.add(&group);
    toolbar.set_content(Some(&prefs_page));
    page.set_child(Some(&toolbar));
    page
}

fn install_drop_targets(
    widget: &impl IsA<gtk::Widget>,
    apply_path: &Rc<dyn Fn(PathBuf)>,
    overlay: &gtk::Box,
    hide_on_leave: bool,
) {
    let actions = gdk::DragAction::COPY | gdk::DragAction::MOVE;
    for content_type in [gdk::FileList::static_type(), glib::Type::STRING] {
        let target = gtk::DropTarget::new(content_type, actions);
        target.connect_accept(|_, _| true);
        target.connect_enter({
            let overlay = overlay.clone();
            move |_, _, _| {
                overlay.set_visible(true);
                gdk::DragAction::COPY
            }
        });
        if hide_on_leave {
            target.connect_leave({
                let overlay = overlay.clone();
                move |_| overlay.set_visible(false)
            });
        }
        target.connect_drop({
            let overlay = overlay.clone();
            let apply_path = apply_path.clone();
            move |_, value, _, _| {
                overlay.set_visible(false);
                if let Some(path) = drop_path(value)
                    && path.is_file()
                {
                    apply_path(path);
                    return true;
                }
                false
            }
        });
        widget.add_controller(target);
    }
}

fn drop_path(value: &glib::Value) -> Option<PathBuf> {
    if let Ok(list) = value.get::<gdk::FileList>()
        && let Some(file) = list.files().first()
    {
        return file.path();
    }
    if let Ok(text) = value.get::<String>() {
        return path_from_uri_list(&text);
    }
    None
}

fn path_from_uri_list(text: &str) -> Option<PathBuf> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Ok((path, _)) = glib::filename_from_uri(line) {
            return Some(path);
        }
        return Some(PathBuf::from(line));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::path_from_uri_list;
    use std::path::PathBuf;

    #[test]
    fn parses_uri_list_drops() {
        assert_eq!(
            path_from_uri_list("file:///tmp/game.exe\n"),
            Some(PathBuf::from("/tmp/game.exe"))
        );
        assert_eq!(
            path_from_uri_list("# comment\nfile:///tmp/other.exe"),
            Some(PathBuf::from("/tmp/other.exe"))
        );
        assert_eq!(path_from_uri_list(""), None);
    }
}
