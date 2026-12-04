use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{artwork, sgdb, steam};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::artwork_ui::{self, ArtworkCatalog};
use crate::i18n::{tr, tr_args};
use crate::ui_common;
use crate::{library, UiRefs};

pub fn open_edit_dialog(refs: &Rc<UiRefs>, game: &steam::LibraryGame) {
    let dialog = adw::Window::builder()
        .title(tr("Edit game"))
        .transient_for(&refs.window)
        .modal(true)
        .default_width(640)
        .default_height(620)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new(&tr_args("Edit {name}", &[("name", &game.name)]), "");
    header.set_title_widget(Some(&title));
    toolbar.add_top_bar(&header);

    let page = adw::PreferencesPage::new();
    let details = adw::PreferencesGroup::builder()
        .title(tr("Game details"))
        .build();
    let name_list = gtk::ListBox::new();
    name_list.set_selection_mode(gtk::SelectionMode::None);
    name_list.add_css_class("boxed-list");
    let name_row = adw::EntryRow::builder().title(tr("Game name")).build();
    name_row.set_text(&game.name);
    name_list.append(&name_row);
    let store_row = adw::EntryRow::builder().title(tr("Steam app ID")).build();
    if let Some(saved) = steam::stored_store_appid(game) {
        store_row.set_text(&saved.to_string());
    }
    name_list.append(&store_row);
    details.add(&name_list);

    let saved_id = Rc::new(RefCell::new(steam::stored_store_appid(game)));
    let save = gtk::Button::with_label(&tr("Save changes"));
    save.add_css_class("suggested-action");
    save.set_halign(gtk::Align::End);
    save.set_margin_top(4);
    save.set_margin_bottom(4);
    save.set_visible(false);
    details.add(&save);
    page.add(&details);

    let artwork_group = adw::PreferencesGroup::builder().title(tr("Artwork")).build();
    if sgdb::has_key() {
        let row = adw::ActionRow::builder()
            .title(tr("Artwork Variants"))
            .subtitle(tr("Pick a different SteamGridDB variant for each type."))
            .build();
        let change = gtk::Button::with_label(&tr("Change"));
        change.set_valign(gtk::Align::Center);
        row.add_suffix(&change);
        let refs_for_change = refs.clone();
        let game_for_change = game.clone();
        change.connect_clicked(move |_| {
            open_variant_editor(&refs_for_change, &game_for_change);
        });
        artwork_group.add(&row);
    } else {
        let row = adw::ActionRow::builder()
            .title(tr("SteamGridDB API key"))
            .subtitle(tr("Add a key to change artwork variants."))
            .build();
        let setup = gtk::Button::with_label(&tr("Set up"));
        setup.add_css_class("suggested-action");
        setup.set_valign(gtk::Align::Center);
        let refs_for_setup = refs.clone();
        let dialog_for_setup = dialog.clone();
        setup.connect_clicked(move |_| {
            dialog_for_setup.close();
            crate::setup_dialog::open_setup_dialog(&refs_for_setup);
        });
        row.add_suffix(&setup);
        artwork_group.add(&row);
    }
    page.add(&artwork_group);

    let danger = adw::PreferencesGroup::builder().title(tr("Danger zone")).build();
    let reset_row = adw::ActionRow::builder()
        .title(tr("Reset to official Steam artwork"))
        .subtitle(tr("Replaces the current artwork with Steam's official images."))
        .build();
    let reset = gtk::Button::with_label(&tr("Reset"));
    reset.set_valign(gtk::Align::Center);
    let refs_for_reset = refs.clone();
    let game_for_reset = game.clone();
    reset.connect_clicked(move |_| {
        let refs = refs_for_reset.clone();
        let game = game_for_reset.clone();
        ui_common::toast(&refs.toast, &tr("Loading artwork…"));
        ui_common::run_async(
            move || artwork::ensure_artwork(&game, true),
            move |messages| {
                let text = if messages.is_empty() {
                    tr("Official artwork refreshed")
                } else {
                    messages.join(", ")
                };
                ui_common::toast(&refs.toast, &text);
                library::refresh(&refs);
            },
        );
    });
    reset_row.add_suffix(&reset);
    danger.add(&reset_row);

    let remove_row = adw::ActionRow::builder()
        .title(tr("Remove from Steam"))
        .subtitle(tr("Deletes the shortcut and its artwork."))
        .build();
    let remove = gtk::Button::with_label(&tr("Remove"));
    remove.add_css_class("destructive-action");
    remove.set_valign(gtk::Align::Center);
    let refs_for_remove = refs.clone();
    let game_for_remove = game.clone();
    let dialog_for_remove = dialog.clone();
    remove.connect_clicked(move |_| {
        confirm_remove(&refs_for_remove, &game_for_remove, &dialog_for_remove);
    });
    remove_row.add_suffix(&remove);
    danger.add(&remove_row);
    page.add(&danger);

    let content = gtk::Overlay::new();
    content.set_child(Some(&page));
    let focus_sink = gtk::Box::new(gtk::Orientation::Vertical, 0);
    focus_sink.set_size_request(1, 1);
    focus_sink.set_can_focus(true);
    focus_sink.set_focusable(true);
    focus_sink.set_focus_on_click(false);
    focus_sink.set_halign(gtk::Align::Start);
    focus_sink.set_valign(gtk::Align::Start);
    focus_sink.set_opacity(0.0);
    content.add_overlay(&focus_sink);
    toolbar.set_content(Some(&content));
    name_row.set_focusable(false);
    store_row.set_focusable(false);
    gtk::prelude::GtkWindowExt::set_focus(&dialog, Some(&focus_sink));
    let name_row_for_idle = name_row.clone();
    let store_row_for_idle = store_row.clone();
    glib::idle_add_local_once(move || {
        name_row_for_idle.set_focusable(true);
        store_row_for_idle.set_focusable(true);
    });
    dialog.set_content(Some(&toolbar));

    let update_save = {
        let save = save.clone();
        let name_row = name_row.clone();
        let store_row = store_row.clone();
        let saved_id = saved_id.clone();
        let original_name = game.name.clone();
        Rc::new(move || {
            let current_name = name_row.text().trim().to_string();
            let current_id = store_row.text().trim().to_string();
            let saved_text = saved_id.borrow().map(|value| value.to_string()).unwrap_or_default();
            save.set_visible(!current_name.is_empty() && (current_name != original_name || current_id != saved_text));
        })
    };
    name_row.connect_changed({
        let update_save = update_save.clone();
        move |_| update_save()
    });
    store_row.connect_changed({
        let update_save = update_save.clone();
        move |_| update_save()
    });
    update_save();

    let dialog_for_save = dialog.clone();
    let refs_for_save = refs.clone();
    let game_for_save = game.clone();
    let saved_id_for_save = saved_id.clone();
    let store_row_for_save = store_row.clone();
    save.connect_clicked(move |_| {
        let new_name = name_row.text().trim().to_string();
        let id_text = store_row_for_save.text().trim().to_string();
        if new_name.is_empty() {
            ui_common::toast(&refs_for_save.toast, &tr("The game name cannot be empty."));
            return;
        }
        let new_store = if id_text.is_empty() {
            None
        } else {
            match id_text.parse::<u64>() {
                Ok(value) => Some(value),
                Err(_) => {
                    ui_common::toast(&refs_for_save.toast, &tr("The Steam app ID must be a number."));
                    return;
                }
            }
        };
        let old_store = *saved_id_for_save.borrow();
        if new_name != game_for_save.name {
            let result = steam::rename_game(&game_for_save, &new_name, new_store);
            if result.ok {
                ui_common::toast(&refs_for_save.toast, &result.message);
                dialog_for_save.close();
                library::refresh(&refs_for_save);
            } else {
                ui_common::toast(&refs_for_save.toast, &result.message);
            }
        } else if new_store != old_store {
            let result = steam::set_store_appid(game_for_save.appid, new_store);
            match result {
                Ok(()) => {
                    if let Some(id) = new_store {
                        let game = game_for_save.clone();
                        let refs = refs_for_save.clone();
                        let dialog = dialog_for_save.clone();
                        ui_common::run_async(
                            move || {
                                let outcome = artwork::install_artwork(
                                    &game,
                                    &nonsteam_core::paths::grid_dir(
                                        &nonsteam_core::paths::config_dir(
                                            &nonsteam_core::paths::steam_root().unwrap_or_default(),
                                            None,
                                        )
                                        .unwrap_or_default(),
                                    ),
                                    Some(id),
                                    true,
                                    None,
                                );
                                outcome
                            },
                            move |_| {
                                ui_common::toast(&refs.toast, &tr("Artwork is ready"));
                                dialog.close();
                                library::refresh(&refs);
                            },
                        );
                    } else {
                        dialog_for_save.close();
                        library::refresh(&refs_for_save);
                    }
                }
                Err(error) => ui_common::toast(&refs_for_save.toast, &error.to_string()),
            }
        } else {
            dialog_for_save.close();
        }
    });

    if steam::stored_store_appid(game).is_none() {
        let game = game.clone();
        let store_row = store_row.clone();
        let saved_id = saved_id.clone();
        let update_save = update_save.clone();
        ui_common::run_async(
            move || steam::store_appid_for(&game),
            move |resolved| {
                if let Some(id) = resolved {
                    if store_row.text().trim().is_empty() {
                        store_row.set_text(&id.to_string());
                        *saved_id.borrow_mut() = Some(id);
                        update_save();
                    }
                }
            },
        );
    }

    dialog.present();
}

fn confirm_remove(refs: &Rc<UiRefs>, game: &steam::LibraryGame, parent: &adw::Window) {
    let alert = adw::AlertDialog::builder()
        .heading(tr_args("Remove {name}?", &[("name", &game.name)]))
        .body(tr("Deletes the non-Steam shortcut and its artwork. If Steam is open, restart it to see the change."))
        .build();
    alert.add_response("cancel", &tr("Cancel"));
    alert.add_response("remove", &tr("Remove"));
    alert.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    let refs = refs.clone();
    let game = game.clone();
    let dialog = parent.clone();
    alert.connect_response(None, move |_, response| {
        if response != "remove" {
            return;
        }
        let result = nonsteam_core::paths::steam_root()
            .ok_or_else(|| "Steam installation not found".to_string())
            .and_then(|root| {
                steam::delete_game_full(&root, None, game.appid, &game.name)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(result) => {
                ui_common::toast(&refs.toast, &result.message);
                dialog.close();
                library::refresh(&refs);
            }
            Err(error) => ui_common::toast(&refs.toast, &error),
        }
    });
    alert.present(Some(parent));
}

fn open_variant_editor(refs: &Rc<UiRefs>, game: &steam::LibraryGame) {
    let dialog = adw::Window::builder()
        .title(tr("Artwork"))
        .transient_for(&refs.window)
        .modal(true)
        .default_width(680)
        .default_height(720)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar.add_top_bar(&header);
    let page = adw::PreferencesPage::new();
    let intro = adw::PreferencesGroup::builder()
        .title(&game.name)
        .description(tr("This is what Steam uses now. Click a card to change only that artwork."))
        .build();
    page.add(&intro);
    let status = ui_common::status_label("");
    let group = adw::PreferencesGroup::new();
    page.add(&group);
    toolbar.set_content(Some(&page));

    let apply = gtk::Button::with_label(&tr("Save changes"));
    apply.add_css_class("suggested-action");
    apply.set_sensitive(false);
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bottom.set_margin_top(10);
    bottom.set_margin_bottom(10);
    bottom.set_margin_start(18);
    bottom.set_margin_end(18);
    bottom.append(&status);
    status.set_hexpand(true);
    bottom.append(&apply);
    toolbar.add_bottom_bar(&bottom);

    let root = adw::NavigationPage::new(&toolbar, &tr("Artwork"));
    root.set_tag(Some("artwork-root"));
    let _ = &root;
    dialog.set_content(Some(&toolbar));

    let choices = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
    let catalog = Rc::new(RefCell::new(None::<ArtworkCatalog>));
    let container = gtk::Box::new(gtk::Orientation::Vertical, 10);
    group.add(&container);
    let status_for_load = status.clone();
    let game_for_load = game.clone();
    let catalog_for_load = catalog.clone();
    let apply_for_load = apply.clone();
    let choices_for_load = choices.clone();
    let dialog_for_load = dialog.clone();
    let load: Rc<dyn Fn()> = Rc::new(move || {
        status_for_load.set_text(&tr("Loading artwork…"));
        let game = game_for_load.clone();
        let container = container.clone();
        let catalog_slot = catalog_for_load.clone();
        let parent = dialog_for_load.clone();
        let apply = apply_for_load.clone();
        let choices = choices_for_load.clone();
        let status = status_for_load.clone();
        ui_common::run_async(
            move || artwork_ui::load_catalog(&game.name, steam::store_appid_for(&game)),
            move |result| {
                let catalog_value = match result {
                    Ok(value) => value,
                    Err(error) => {
                        status.set_text(&format!("{}: {error}", tr("Loading artwork…")));
                        return;
                    }
                };
                while let Some(child) = container.first_child() {
                    container.remove(&child);
                }
                let slots_grid = gtk::Grid::builder()
                    .column_homogeneous(true)
                    .column_spacing(10)
                    .row_spacing(10)
                    .build();
                for (index, spec) in artwork_ui::slot_specs().iter().enumerate() {
                    let key = spec.key.to_string();
                    let catalog_for_card = catalog_value.clone();
                    let choices_for_card = choices.clone();
                    let parent_for_card = parent.clone();
                    let apply_for_card = apply.clone();
                    let status_for_card = status.clone();
                    let card = artwork_ui::slot_card(
                        &catalog_value,
                        &choices.borrow(),
                        &key,
                        {
                            let key = key.clone();
                            let catalog = catalog_for_card.clone();
                            let choices = choices_for_card.clone();
                            let parent = parent_for_card.clone();
                            let apply = apply_for_card.clone();
                            let status = status_for_card.clone();
                            move || {
                                let current = choices.borrow().get(&key).cloned();
                                let on_pick: Rc<dyn Fn(String)> = {
                                    let choices = choices.clone();
                                    let key = key.clone();
                                    let apply = apply.clone();
                                    let status = status.clone();
                                    Rc::new(move |url| {
                                        choices.borrow_mut().insert(key.clone(), url);
                                        apply.set_sensitive(true);
                                        status.set_text(&tr("Artwork is ready"));
                                    })
                                };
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
                    slots_grid.attach(&card, (index % 3) as i32, (index / 3) as i32, 1, 1);
                }
                container.append(&slots_grid);
                status.set_text("");
                apply.set_sensitive(false);
                *catalog_slot.borrow_mut() = Some(catalog_value);
            },
        );
    });
    load();

    let apply_for_click = apply.clone();
    let choices_for_click = choices.clone();
    let catalog_for_click = catalog.clone();
    let game_for_click = game.clone();
    let dialog_for_click = dialog.clone();
    let refs_for_click = refs.clone();
    apply.connect_clicked(move |_| {
        let Some(catalog_value) = catalog_for_click.borrow().clone() else {
            return;
        };
        let choices = choices_for_click.borrow().clone();
        if choices.is_empty() {
            return;
        }
        let only: BTreeSet<String> = choices.keys().cloned().collect();
        let game = game_for_click.clone();
        let choices_for_work = choices.clone();
        let catalog_for_work = catalog_value.clone();
        let refs_for_cb = refs_for_click.clone();
        let dialog_for_cb = dialog_for_click.clone();
        apply_for_click.set_sensitive(false);
        ui_common::run_async(
            move || -> Result<(), String> {
                let root = nonsteam_core::paths::steam_root()
                    .ok_or_else(|| tr("Steam installation not found"))?;
                let config = nonsteam_core::paths::config_dir(&root, None)
                    .ok_or_else(|| tr("No Steam user config found"))?;
                let grid = nonsteam_core::paths::grid_dir(&config);
                let results = artwork::build_assets(
                    &catalog_for_work.art,
                    game.appid,
                    &grid,
                    catalog_for_work.store_id,
                    &choices_for_work,
                    Some(&only),
                    Some(&catalog_for_work.native),
                    true,
                );
                let failures: Vec<String> = results
                    .iter()
                    .filter(|result| !result.error.is_empty())
                    .map(|result| format!("{}: {}", result.key, result.error))
                    .collect();
                if !failures.is_empty() {
                    return Err(failures.join(", "));
                }
                let icon = grid.join(format!("{}_icon.png", game.appid));
                let _ = steam::update_shortcut_icon(game.appid, &icon);
                Ok(())
            },
            move |result| {
                match result {
                    Ok(()) => {
                        ui_common::toast(&refs_for_cb.toast, &tr("Artwork is ready"));
                        dialog_for_cb.close();
                        library::refresh(&refs_for_cb);
                    }
                    Err(error) => ui_common::toast(&refs_for_cb.toast, &error),
                }
            },
        );
    });

    dialog.present();
}
