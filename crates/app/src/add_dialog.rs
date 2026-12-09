use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{artwork, detection, paths, steam};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use crate::artwork_ui::{self, ArtworkCatalog};
use crate::i18n::tr;
use crate::ui_common;
use crate::{UiRefs, library, ui_builder};

type Rebuild = Rc<dyn Fn()>;
type RebuildHolder = Rc<RefCell<Option<Rebuild>>>;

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
    let navigation: adw::NavigationView = dialog_builder.object("navigation").expect("navigation");

    let builder = ui_builder("add-select");
    let select_page: adw::NavigationPage = builder.object("select_page").expect("select page");
    let executable_row: adw::ActionRow = builder.object("executable_row").expect("executable row");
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

    choose_button.connect_clicked({
        let parent_window = refs.window.clone();
        let state = state.clone();
        let executable_row = executable_row.clone();
        let name_row = name_row.clone();
        let search_button = search_button.clone();
        move |_| {
            let chooser = gtk::FileDialog::builder()
                .title(tr("Select the game executable"))
                .build();
            let state = state.clone();
            let executable_row = executable_row.clone();
            let name_row = name_row.clone();
            let search_button = search_button.clone();
            chooser.open(
                Some(&parent_window),
                None::<&gio::Cancellable>,
                move |result| {
                    let Ok(file) = result else {
                        return;
                    };
                    let Some(path) = file.path() else {
                        return;
                    };
                    let detected = detection::detect_name(&path);
                    executable_row.set_subtitle(&path.to_string_lossy());
                    {
                        let mut state_value = state.borrow_mut();
                        state_value.path = Some(path);
                        state_value.name = detected.clone();
                    }
                    name_row.set_sensitive(true);
                    search_button.set_sensitive(true);
                    name_row.set_text(&detected);
                    search_button.emit_clicked();
                },
            );
        }
    });

    search_button.connect_clicked({
        let state = state.clone();
        let match_group = match_group.clone();
        let match_combo = match_combo.clone();
        let name_row = name_row.clone();
        let appid_row = appid_row.clone();
        let search_button = search_button.clone();
        let dialog = dialog.clone();
        let window_height = refs.window.height();
        move |_| {
            match_group.set_visible(true);
            appid_row.set_visible(true);
            let term = name_row.text().trim().to_string();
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
            }
            let placeholder = tr("Search to find a match");
            match_combo.set_model(Some(&gtk::StringList::new(&[placeholder.as_str()])));
            match_combo.set_selected(0);
            search_button.set_sensitive(false);
            ui_common::fit_dialog_to_content(&dialog, window_height, 420, 24);
            let state = state.clone();
            let match_group = match_group.clone();
            let match_combo = match_combo.clone();
            let search_button = search_button.clone();
            let dialog_for_done = dialog.clone();
            ui_common::run_async(
                move || artwork::steam_search(&term, 8, true),
                move |result| {
                    search_button.set_sensitive(true);
                    match result {
                        Ok(results) => {
                            let names: Vec<String> =
                                results.iter().map(|item| item.name.clone()).collect();
                            let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
                            match_combo.set_model(Some(&gtk::StringList::new(&name_refs)));
                            match_combo.set_sensitive(!results.is_empty());
                            if results.is_empty() {
                                state.borrow_mut().results.clear();
                                state.borrow_mut().selected = None;
                                match_group.set_description(Some(&tr(
                                    "No Steam match. Generated artwork will be used.",
                                )));
                            } else {
                                match_combo.set_selected(0);
                                state.borrow_mut().selected = Some(results[0].clone());
                                state.borrow_mut().results = results;
                                match_group.set_description(Some(&tr(
                                    "Select the matching game, then continue.",
                                )));
                            }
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
        }
    });

    match_combo.connect_selected_notify({
        let state = state.clone();
        move |combo| {
            let mut value = state.borrow_mut();
            if let Some(result) = value.results.get(combo.selected() as usize).cloned() {
                value.selected = Some(result);
            }
        }
    });

    use_appid.connect_clicked({
        let state = state.clone();
        let appid_row = appid_row.clone();
        let name_row = name_row.clone();
        let match_group = match_group.clone();
        move |_| {
            let raw = appid_row.text().trim().to_string();
            let Ok(id) = raw.parse::<u64>() else {
                match_group.set_description(Some(&tr("Enter a numeric Steam app ID.")));
                return;
            };
            if id == 0 {
                match_group.set_description(Some(&tr("Enter a numeric Steam app ID.")));
                return;
            }
            let name = name_row.text().trim().to_string();
            let name = if name.is_empty() {
                id.to_string()
            } else {
                name
            };
            state.borrow_mut().selected = Some(artwork::SearchResult {
                id,
                name: name.clone(),
                tiny_image: String::new(),
                kind: "game".to_string(),
            });
            match_group.set_description(Some(&format!("{}: {id}", tr("Steam app ID"))));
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
        let detected = detection::detect_name(&path);
        executable_row.set_subtitle(&path.to_string_lossy());
        {
            let mut state_value = state.borrow_mut();
            state_value.path = Some(path);
            state_value.name = detected.clone();
        }
        name_row.set_sensitive(true);
        search_button.set_sensitive(true);
        name_row.set_text(&detected);
        let search_button = search_button.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            search_button.emit_clicked();
        });
        #[cfg(debug_assertions)]
        if std::env::var_os("NONSTEAM_TEST_CONTINUE").is_some() {
            let continue_button = continue_button.clone();
            glib::timeout_add_seconds_local_once(4, move || {
                continue_button.emit_clicked();
            });
        }
    }

    ui_common::fit_dialog_to_content(&dialog, refs.window.height(), 420, 24);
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
