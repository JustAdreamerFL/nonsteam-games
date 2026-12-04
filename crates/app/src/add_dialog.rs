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
use crate::{library, UiRefs};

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
    let dialog = adw::Window::builder()
        .title(tr("Add Game"))
        .transient_for(&refs.window)
        .modal(true)
        .default_width(760)
        .default_height(600)
        .build();

    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::None);
    stack.set_vexpand(true);
    stack.set_hexpand(true);
    dialog.set_content(Some(&stack));

    let select_toolbar = adw::ToolbarView::new();
    let select_header = adw::HeaderBar::new();
    let select_title = adw::WindowTitle::new(&tr("Add Game"), "");
    select_header.set_title_widget(Some(&select_title));
    select_toolbar.add_top_bar(&select_header);

    let page = adw::PreferencesPage::new();
    let choose_group = adw::PreferencesGroup::builder()
        .title(tr("Game executable"))
        .build();
    let executable_row = adw::ActionRow::builder()
        .title(tr("Game executable"))
        .subtitle(tr("Choose the game executable first."))
        .build();
    let choose = gtk::Button::with_label(&tr("Choose…"));
    choose.set_valign(gtk::Align::Center);
    executable_row.add_suffix(&choose);
    choose_group.add(&executable_row);
    let name_list = gtk::ListBox::new();
    name_list.set_selection_mode(gtk::SelectionMode::None);
    name_list.add_css_class("boxed-list");
    let name_row = adw::EntryRow::builder().title(tr("Game name")).build();
    name_list.append(&name_row);
    choose_group.add(&name_list);
    page.add(&choose_group);

    let match_group = adw::PreferencesGroup::builder()
        .title(tr("Steam match"))
        .build();
    let match_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    match_row.set_margin_top(6);
    match_row.set_margin_bottom(6);
    let placeholder = tr("Search to find a match");
    let dropdown = gtk::DropDown::from_strings(&[placeholder.as_str()]);
    dropdown.set_hexpand(true);
    dropdown.set_sensitive(false);
    match_row.append(&dropdown);
    let search = gtk::Button::with_label(&tr("Search Steam"));
    match_row.append(&search);
    match_group.add(&match_row);
    let manual_list = gtk::ListBox::new();
    manual_list.set_selection_mode(gtk::SelectionMode::None);
    manual_list.add_css_class("boxed-list");
    manual_list.set_visible(false);
    let appid_row = adw::EntryRow::builder().title(tr("Steam app ID")).build();
    appid_row.set_input_purpose(gtk::InputPurpose::Digits);
    let use_appid = gtk::Button::with_label(&tr("Use"));
    use_appid.set_valign(gtk::Align::Center);
    appid_row.add_suffix(&use_appid);
    manual_list.append(&appid_row);
    match_group.add(&manual_list);
    let status = ui_common::status_label(&tr("Choose the game executable first."));
    match_group.add(&status);
    page.add(&match_group);
    select_toolbar.set_content(Some(&page));

    let select_bottom = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    select_bottom.set_halign(gtk::Align::End);
    select_bottom.set_margin_top(12);
    select_bottom.set_margin_bottom(12);
    select_bottom.set_margin_end(18);
    let continue_button = gtk::Button::with_label(&tr("Continue"));
    continue_button.add_css_class("suggested-action");
    continue_button.set_sensitive(false);
    select_bottom.append(&continue_button);
    select_toolbar.add_bottom_bar(&select_bottom);
    stack.add_named(&select_toolbar, Some("select"));
    stack.set_visible_child_name("select");

    let state = Rc::new(RefCell::new(AddState::default()));

    choose.connect_clicked({
        let dialog = dialog.clone();
        let state = state.clone();
        let executable_row = executable_row.clone();
        let name_row = name_row.clone();
        let search = search.clone();
        move |_| {
            let chooser = gtk::FileDialog::builder()
                .title(tr("Select the game executable"))
                .build();
            let state = state.clone();
            let executable_row = executable_row.clone();
            let name_row = name_row.clone();
            let search = search.clone();
            chooser.open(
                Some(&dialog),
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
                    name_row.set_text(&detected);
                    let mut state_value = state.borrow_mut();
                    state_value.path = Some(path);
                    state_value.name = detected;
                    drop(state_value);
                    search.emit_clicked();
                },
            );
        }
    });

    search.connect_clicked({
        let state = state.clone();
        let status = status.clone();
        let dropdown = dropdown.clone();
        let name_row = name_row.clone();
        let manual_list = manual_list.clone();
        move |_| {
            manual_list.set_visible(true);
            let term = name_row.text().trim().to_string();
            if term.is_empty() {
                status.set_text(&tr("Enter a game name first."));
                return;
            }
            status.set_text(&tr("Searching Steam..."));
            let state = state.clone();
            let status = status.clone();
            let dropdown = dropdown.clone();
            ui_common::run_async(
                move || artwork::steam_search(&term, 8, true),
                move |result| match result {
                    Ok(results) => {
                        let names: Vec<String> =
                            results.iter().map(|item| item.name.clone()).collect();
                        let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
                        dropdown.set_model(Some(&gtk::StringList::new(&name_refs)));
                        dropdown.set_sensitive(!results.is_empty());
                        if results.is_empty() {
                            state.borrow_mut().results.clear();
                            state.borrow_mut().selected = None;
                            status.set_text(&tr("No Steam match. Generated artwork will be used."));
                        } else {
                            dropdown.set_selected(0);
                            state.borrow_mut().selected = Some(results[0].clone());
                            state.borrow_mut().results = results;
                            status.set_text(&tr("Select the matching game, then continue."));
                        }
                    }
                    Err(error) => {
                        state.borrow_mut().selected = None;
                        status.set_text(&format!("{}: {error}", tr("Search failed")));
                    }
                },
            );
        }
    });

    dropdown.connect_selected_notify({
        let state = state.clone();
        move |dropdown| {
            let mut value = state.borrow_mut();
            if let Some(result) = value.results.get(dropdown.selected() as usize).cloned() {
                value.selected = Some(result);
            }
        }
    });

    use_appid.connect_clicked({
        let state = state.clone();
        let appid_row = appid_row.clone();
        let name_row = name_row.clone();
        let status = status.clone();
        move |_| {
            let raw = appid_row.text().trim().to_string();
            let Ok(id) = raw.parse::<u64>() else {
                status.set_text(&tr("Enter a numeric Steam app ID."));
                return;
            };
            if id == 0 {
                status.set_text(&tr("Enter a numeric Steam app ID."));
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
            status.set_text(&format!("{}: {id}", tr("Steam app ID")));
        }
    });

    name_row.connect_changed({
        let continue_button = continue_button.clone();
        move |row| continue_button.set_sensitive(!row.text().trim().is_empty())
    });

    continue_button.connect_clicked({
        let dialog = dialog.clone();
        let select_toolbar = select_toolbar.clone();
        let state = state.clone();
        let name_row = name_row.clone();
        let refs = refs.clone();
        move |_| {
            let value = state.borrow().clone();
            let name = name_row.text().trim().to_string();
            if value.path.is_none() || name.is_empty() {
                return;
            }
            let select_for_back = select_toolbar.clone();
            let dialog_for_back = dialog.clone();
            let on_back: Rc<dyn Fn()> = Rc::new(move || {
                dialog_for_back.set_content(Some(&select_for_back));
            });
            let review = build_review_page(
                &refs,
                &dialog,
                &name,
                value.selected.clone(),
                value.path.clone(),
                on_back,
            );
            dialog.set_content(Some(&review));
            dialog.set_default_size(760, 740);
            review.set_visible(true);
            dialog.queue_draw();
        }
    });

    if let Some(path) = initial_path {
        let detected = detection::detect_name(&path);
        executable_row.set_subtitle(&path.to_string_lossy());
        name_row.set_text(&detected);
        state.borrow_mut().path = Some(path);
        state.borrow_mut().name = detected;
        continue_button.set_sensitive(true);
        let search = search.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            search.emit_clicked();
        });
        #[cfg(debug_assertions)]
        if std::env::var_os("NONSTEAM_TEST_CONTINUE").is_some() {
            let continue_button = continue_button.clone();
            glib::timeout_add_seconds_local_once(4, move || {
                continue_button.emit_clicked();
            });
        }
    }

    dialog.present();
}

fn build_review_page(
    refs: &Rc<UiRefs>,
    parent: &adw::Window,
    name: &str,
    selected: Option<artwork::SearchResult>,
    exe_path: Option<PathBuf>,
    on_back: Rc<dyn Fn()>,
) -> gtk::Widget {
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let back = gtk::Button::from_icon_name("go-previous-symbolic");
    back.set_tooltip_text(Some(&tr("Back")));
    header.pack_start(&back);
    let on_back_for_install = on_back.clone();
    back.connect_clicked(move |_| on_back());
    let title = adw::WindowTitle::new(&tr("Artwork"), "");
    header.set_title_widget(Some(&title));
    toolbar.add_top_bar(&header);

    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title(name)
        .description(tr(
            "These images will be used for the game in your Steam library. Click an artwork to change its variant.",
        ))
        .build();
    let slots_grid = gtk::Grid::builder()
        .column_homogeneous(true)
        .column_spacing(10)
        .row_spacing(10)
        .build();
    group.add(&slots_grid);
    page.add(&group);
    toolbar.set_content(Some(&page));
    toolbar.set_visible(true);
    toolbar.set_vexpand(true);
    toolbar.set_hexpand(true);

    let choices = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
    let catalog = Rc::new(RefCell::new(None::<ArtworkCatalog>));
    let holder: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rebuild: Rc<dyn Fn()> = {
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
                let card = artwork_ui::slot_card(
                    &catalog_value,
                    &choices.borrow(),
                    &key,
                    {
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
                            artwork_ui::open_picker_window(
                                &parent,
                                &key,
                                &catalog,
                                current.as_deref(),
                                on_pick,
                            );
                        }
                    },
                );
                let placement = match key.as_str() {
                    "wide" => (0, 0, 2, 1),
                    "portrait" => (2, 0, 1, 2),
                    "hero" => (0, 1, 2, 1),
                    "icon" => (0, 2, 2, 1),
                    "logo" => (2, 2, 1, 1),
                    _ => (0, index as i32, 1, 1),
                };
                slots_grid.attach(&card, placement.0, placement.1, placement.2, placement.3);
            }
        })
    };
    *holder.borrow_mut() = Some(rebuild.clone());

    let status = ui_common::status_label(&tr("Loading artwork…"));
    let install = gtk::Button::with_label(&tr("Create Shortcut"));
    install.add_css_class("suggested-action");
    install.set_sensitive(false);
    let add_another = gtk::Switch::new();
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bottom.set_margin_top(10);
    bottom.set_margin_bottom(10);
    bottom.set_margin_start(18);
    bottom.set_margin_end(18);
    bottom.append(&gtk::Label::new(Some(&tr("Add another"))));
    bottom.append(&add_another);
    bottom.append(&status);
    status.set_hexpand(true);
    bottom.append(&install);
    toolbar.add_bottom_bar(&bottom);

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
                    status_for_load.set_text(&format!("{}: {error}", tr("Loading artwork…")));
                    ArtworkCatalog::default()
                }
            };
            if catalog_value.store_id.is_some() {
                status_for_load.set_text(&tr("Artwork is ready"));
            } else {
                status_for_load.set_text(&tr("No Steam match. Generated artwork will be used."));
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
                    artwork_ui::open_picker_window(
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
    let status_for_click = status.clone();
    let name_for_click = name.to_string();
    let refs_for_click = refs.clone();
    let on_back_for_install = on_back_for_install.clone();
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
        let on_back_for_install = on_back_for_install.clone();
        install_for_click.set_sensitive(false);
        ui_common::run_async(
            move || -> Result<String, String> {
                let root = paths::steam_root().ok_or_else(|| tr("Steam installation not found"))?;
                let user = paths::active_user(&root, None);
                let path = exe.ok_or_else(|| tr("Choose an executable first."))?;
                let exe = path.to_string_lossy().into_owned();
                let result = steam::apply_game_with_check(
                    &root,
                    user.as_deref(),
                    &exe,
                    &name,
                    "",
                    false,
                )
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
                        on_back_for_install();
                        install_for_cb.set_sensitive(true);
                    } else {
                        dialog.close();
                    }
                }
                Err(error) => {
                    status_for_cb.set_text(&format!("{}: {error}", tr("Install failed")));
                    install_for_cb.set_sensitive(true);
                }
            },
        );
    });

    toolbar.upcast()
}
