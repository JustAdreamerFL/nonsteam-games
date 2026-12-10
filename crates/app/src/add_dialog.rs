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
use crate::i18n::tr;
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

    let builder = ui_builder("add-select");
    let select_page: adw::NavigationPage = builder.object("select_page").expect("select page");
    let executable_row: adw::ActionRow = builder.object("executable_row").expect("executable row");
    let drop_hint: adw::ActionRow = builder.object("drop_hint").expect("drop hint");
    let choose_button: gtk::Button = builder.object("choose_button").expect("choose button");
    let name_row: adw::EntryRow = builder.object("name_row").expect("name row");
    let match_group: adw::PreferencesGroup = builder.object("match_group").expect("match group");
    let match_combo: adw::ComboRow = builder.object("match_combo").expect("match combo");
    let search_button: gtk::Button = builder.object("search_button").expect("search button");
    let appid_row: adw::EntryRow = builder.object("appid_row").expect("appid row");
    let use_appid: gtk::Button = builder.object("use_appid").expect("use appid");
    let continue_button: gtk::Button = builder.object("continue_button").expect("continue button");

    dialog.set_title(&tr("Add Game"));
    select_page.set_title(&tr("Add Game"));
    executable_row.set_title(&tr("Game executable"));
    executable_row.set_subtitle(&tr("Choose the game executable first."));
    drop_hint.set_title(&tr("Drag and drop"));
    drop_hint.set_subtitle(&tr(
        "You can also drop a game .exe here. It works the same as Choose…",
    ));
    choose_button.set_label(&tr("Choose…"));
    name_row.set_title(&tr("Game name"));
    match_group.set_title(&tr("Steam match"));
    match_combo.set_title(&tr("Matching game"));
    search_button.set_label(&tr("Search Steam"));
    appid_row.set_title(&tr("Steam app ID"));
    use_appid.set_label(&tr("Use"));
    continue_button.set_label(&tr("Continue"));

    name_row.set_sensitive(false);
    search_button.set_sensitive(false);
    continue_button.set_sensitive(false);

    let placeholder = tr("Search to find a match");
    match_combo.set_model(Some(&gtk::StringList::new(&[placeholder.as_str()])));
    match_combo.set_selected(0);
    match_combo.set_sensitive(false);

    navigation.push(&select_page);
    navigation.connect_popped({
        let dialog = dialog.clone();
        let window_height = refs.window.height();
        move |_, _| {
            dialog.set_title(&tr("Add Game"));
            ui_common::fit_dialog_to_content(&dialog, window_height, 420, 24);
        }
    });

    let state = Rc::new(RefCell::new(AddState::default()));
    let updating = Rc::new(Cell::new(false));

    // Display one explicit match: a pick from the Steam search page or a
    // manually overridden Steam app ID.
    let display_match: DisplayMatch = {
        let state = state.clone();
        let match_combo = match_combo.clone();
        let match_group = match_group.clone();
        let appid_row = appid_row.clone();
        let updating = updating.clone();
        Rc::new(move |picked, subtitle, overridden| {
            appid_row.set_text(&picked.id.to_string());
            updating.set(true);
            match_combo.set_model(Some(&gtk::StringList::new(&[picked.name.as_str()])));
            match_combo.set_selected(0);
            match_combo.set_sensitive(true);
            updating.set(false);
            match_combo.set_subtitle(subtitle);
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
        let match_combo = match_combo.clone();
        let name_row = name_row.clone();
        let appid_row = appid_row.clone();
        let updating = updating.clone();
        let dialog = dialog.clone();
        let window_height = refs.window.height();
        Rc::new(move || {
            let term = name_row.text().trim().to_string();
            match_group.set_visible(true);
            appid_row.set_visible(true);
            if term.is_empty() {
                match_group.set_description(Some(&tr("Enter a game name first.")));
                return;
            }
            match_group.set_description(Some(&tr("Searching Steam...")));
            match_combo.set_sensitive(false);
            {
                let mut value = state.borrow_mut();
                value.results.clear();
                value.selected = None;
                value.overridden = false;
            }
            let placeholder = tr("Search to find a match");
            updating.set(true);
            match_combo.set_model(Some(&gtk::StringList::new(&[placeholder.as_str()])));
            match_combo.set_selected(0);
            updating.set(false);
            ui_common::fit_dialog_to_content(&dialog, window_height, 420, 24);
            let state = state.clone();
            let match_group = match_group.clone();
            let match_combo = match_combo.clone();
            let appid_row = appid_row.clone();
            let updating = updating.clone();
            let dialog_for_done = dialog.clone();
            ui_common::run_async(
                move || artwork::steam_search(&term, 8, true),
                move |result| {
                    match result {
                        Ok(results) if results.is_empty() => {
                            state.borrow_mut().results.clear();
                            state.borrow_mut().selected = None;
                            match_group.set_description(Some(&tr(
                                "No Steam match. Generated artwork will be used. You can search Steam or enter an app ID.",
                            )));
                        }
                        Ok(results) => {
                            let names: Vec<String> = results
                                .iter()
                                .map(|item| format!("{} ({})", item.name, item.id))
                                .collect();
                            let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
                            updating.set(true);
                            match_combo.set_model(Some(&gtk::StringList::new(&name_refs)));
                            match_combo.set_selected(0);
                            match_combo.set_sensitive(true);
                            updating.set(false);
                            let first = results[0].clone();
                            appid_row.set_text(&first.id.to_string());
                            match_combo.set_subtitle(&tr(
                                "Automatic suggestion. Use Search Steam or the app ID to change it.",
                            ));
                            match_group.set_description(Some(&tr(
                                "Select the matching game, or search Steam for more.",
                            )));
                            let mut value = state.borrow_mut();
                            value.selected = Some(first);
                            value.results = results;
                        }
                        Err(error) => {
                            state.borrow_mut().selected = None;
                            match_group.set_description(Some(&format!(
                                "{}: {error}",
                                tr("Search failed")
                            )));
                        }
                    }
                    ui_common::fit_dialog_to_content(&dialog_for_done, window_height, 420, 24);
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

    search_button.connect_clicked({
        let navigation = navigation.clone();
        let dialog = dialog.clone();
        let name_row = name_row.clone();
        let display_match = display_match.clone();
        move |_| {
            let query = name_row.text().trim().to_string();
            let navigation_for_pick = navigation.clone();
            let display_match = display_match.clone();
            let on_pick: Rc<dyn Fn(artwork::SearchResult)> = Rc::new(move |picked| {
                let subtitle = tr("Selected from Steam search.");
                display_match(picked, &subtitle, false);
                navigation_for_pick.pop();
            });
            let page = add_search::build_search_page(&query, on_pick);
            dialog.set_title(&tr("Search Steam"));
            navigation.push(&page);
        }
    });

    match_combo.connect_selected_notify({
        let state = state.clone();
        let appid_row = appid_row.clone();
        let match_combo = match_combo.clone();
        let updating = updating.clone();
        move |combo| {
            if updating.get() {
                return;
            }
            let selected = state
                .borrow()
                .results
                .get(combo.selected() as usize)
                .cloned();
            if let Some(result) = selected {
                state.borrow_mut().selected = Some(result.clone());
                state.borrow_mut().overridden = false;
                appid_row.set_text(&result.id.to_string());
                match_combo.set_subtitle(&tr("Selected suggestion."));
            }
        }
    });

    let apply_appid: Rc<dyn Fn()> = {
        let appid_row = appid_row.clone();
        let name_row = name_row.clone();
        let match_group = match_group.clone();
        let display_match = display_match.clone();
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
            match_group.set_description(Some(&tr("Looking up the Steam app ID…")));
            let fallback_name = name_row.text().trim().to_string();
            let display_match = display_match.clone();
            let match_group = match_group.clone();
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

    appid_row.connect_changed({
        let state = state.clone();
        let match_combo = match_combo.clone();
        move |row| {
            let value = state.borrow();
            let Some(selected) = value.selected.as_ref() else {
                return;
            };
            let text = row.text().trim().to_string();
            if text != selected.id.to_string() {
                match_combo.set_subtitle(&tr("App ID changed. Press Use to override."));
            } else if value.overridden {
                match_combo.set_subtitle(&tr("Overridden by Steam app ID."));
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

    name_row.connect_apply({
        let search_button = search_button.clone();
        move |_| search_button.emit_clicked()
    });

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

    // Drag and drop: a file dropped anywhere on the page takes the same path as
    // the Choose button. The executable row highlights while the drag hovers.
    {
        let file_target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        file_target.connect_enter({
            let executable_row = executable_row.clone();
            move |_, _, _| {
                executable_row.add_css_class("drop-active");
                gdk::DragAction::COPY
            }
        });
        file_target.connect_leave({
            let executable_row = executable_row.clone();
            move |_| executable_row.remove_css_class("drop-active")
        });
        file_target.connect_drop({
            let executable_row = executable_row.clone();
            let apply_path = apply_path.clone();
            move |_, value, _, _| {
                executable_row.remove_css_class("drop-active");
                if let Some(path) = drop_path(value)
                    && path.is_file()
                {
                    apply_path(path);
                    return true;
                }
                false
            }
        });
        select_page.add_controller(file_target);

        let uri_target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::COPY);
        uri_target.connect_enter({
            let executable_row = executable_row.clone();
            move |_, _, _| {
                executable_row.add_css_class("drop-active");
                gdk::DragAction::COPY
            }
        });
        uri_target.connect_leave({
            let executable_row = executable_row.clone();
            move |_| executable_row.remove_css_class("drop-active")
        });
        uri_target.connect_drop({
            let executable_row = executable_row.clone();
            let apply_path = apply_path.clone();
            move |_, value, _, _| {
                executable_row.remove_css_class("drop-active");
                if let Some(path) = drop_path(value)
                    && path.is_file()
                {
                    apply_path(path);
                    return true;
                }
                false
            }
        });
        select_page.add_controller(uri_target);
    }

    ui_common::fit_dialog_to_content(&dialog, refs.window.height(), 420, 24);
    crate::track_dialog(&dialog);
    dialog.present(Some(&refs.window));
}

fn build_review_page(
    refs: &Rc<UiRefs>,
    parent: &adw::Dialog,
    navigation: &adw::NavigationView,
    name: &str,
    selected: Option<artwork::SearchResult>,
    exe_path: Option<PathBuf>,
) -> adw::NavigationPage {
    let builder = ui_builder("add-artwork");
    let page: adw::NavigationPage = builder.object("artwork_page").expect("artwork page");
    let group: adw::PreferencesGroup = builder.object("artwork_group").expect("artwork group");
    let slots_grid: gtk::Grid = builder.object("slots_grid").expect("slots grid");
    let status: gtk::Label = builder.object("status_label").expect("status label");
    let install: gtk::Button = builder.object("install_button").expect("install button");
    let add_another: gtk::Switch = builder.object("add_another").expect("add another");
    let add_another_label: gtk::Label = builder
        .object("add_another_label")
        .expect("add another label");

    page.set_title(&tr("Artwork"));
    group.set_title(name);
    group.set_description(Some(&tr(
        "These images will be used for the game in your Steam library. Click an artwork to change its variant.",
    )));
    install.set_label(&tr("Create Shortcut"));
    add_another_label.set_label(&tr("Add another"));
    status.set_label(&tr("Loading artwork…"));
    install.set_sensitive(false);

    let choices = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
    let catalog = Rc::new(RefCell::new(None::<ArtworkCatalog>));
    let holder: RebuildHolder = Rc::new(RefCell::new(None));
    let container_height = refs.window.height();
    let rebuild: Rebuild = {
        let choices = choices.clone();
        let catalog = catalog.clone();
        let holder = holder.clone();
        let parent = parent.clone();
        let slots_grid = slots_grid.clone();
        Rc::new(move || {
            while let Some(child) = slots_grid.first_child() {
                slots_grid.remove(&child);
            }
            let Some(catalog_value) = catalog.borrow().clone() else {
                return;
            };
            for (index, spec) in artwork_ui::slot_specs().iter().enumerate() {
                let key = spec.key.to_string();
                let catalog_for_card = catalog_value.clone();
                let choices_for_card = choices.clone();
                let holder_for_card = holder.clone();
                let parent_for_card = parent.clone();
                let card = artwork_ui::slot_card(&catalog_value, &choices.borrow(), &key, {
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
                        artwork_ui::open_picker_dialog(
                            &parent,
                            container_height,
                            &key,
                            &catalog,
                            current.as_deref(),
                            on_pick,
                        );
                    }
                });
                slots_grid.attach(&card, (index % 3) as i32, (index / 3) as i32, 1, 1);
            }
            ui_common::fit_dialog_to_content(&parent, container_height, 560, 24);
        })
    };
    *holder.borrow_mut() = Some(rebuild.clone());

    let load_name = name.to_string();
    let load_selected = selected.clone();
    let status_for_load = status.clone();
    let catalog_for_load = catalog.clone();
    let rebuild_for_load = rebuild.clone();
    let install_for_load = install.clone();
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
                    status_for_load.set_label(&format!("{}: {error}", tr("Loading artwork…")));
                    ArtworkCatalog::default()
                }
            };
            if catalog_value.store_id.is_some() {
                status_for_load.set_label(&tr("Artwork is ready"));
            } else {
                status_for_load.set_label(&tr("No Steam match. Generated artwork will be used."));
            }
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
                        container_height,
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
    let status_for_click = status.clone();
    let name_for_click = name.to_string();
    let refs_for_click = refs.clone();
    let navigation_for_install = navigation.clone();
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
        let status_for_cb = status_for_click.clone();
        let navigation_for_install = navigation_for_install.clone();
        install_for_click.set_sensitive(false);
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
                        install_for_cb.set_sensitive(true);
                    } else {
                        dialog.close();
                    }
                }
                Err(error) => {
                    status_for_cb.set_label(&format!("{}: {error}", tr("Install failed")));
                    install_for_cb.set_sensitive(true);
                }
            },
        );
    });

    page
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
