use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{artwork, live_artwork, sgdb, shortcut, steam};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

use crate::add_dialog;
use crate::artwork_ui::{self, ArtworkCatalog};
use crate::i18n::{tr, tr_args};
use crate::ui_common;
use crate::{UiRefs, library, ui_builder};

type ArtworkPickedFn = Rc<dyn Fn(&str, &str)>;

fn exe_dirty(chosen: &Rc<RefCell<Option<PathBuf>>>, original: &str) -> bool {
    let borrow = chosen.borrow();
    let Some(path) = borrow.as_ref() else {
        return false;
    };
    path.to_string_lossy() != original.trim_matches('"')
}

pub fn open_edit_dialog(refs: &Rc<UiRefs>, game: &steam::LibraryGame) {
    let builder = ui_builder("edit");
    let dialog: adw::Dialog = builder.object("edit_dialog").expect("edit dialog");
    let edit_title: adw::WindowTitle = builder.object("edit_title").expect("edit title");
    let preview_group: adw::PreferencesGroup =
        builder.object("preview_group").expect("preview group");
    // The artwork banner is the shared hover card: no caption and no caption
    // gradient here, a centred Edit pill on hover, and a click anywhere on
    // the artwork opens the variant editor. Same component as the library
    // grid card.
    let banner = crate::art_card::ArtCard::banner(170, &crate::art_card::edit_label());
    preview_group.add(&banner.button());
    let details_group: adw::PreferencesGroup =
        builder.object("details_group").expect("details group");
    let match_group: adw::PreferencesGroup = builder.object("match_group").expect("match group");
    let match_row: adw::ActionRow = builder.object("match_row").expect("match row");
    let match_button: gtk::Button = builder.object("match_button").expect("match button");
    let name_entry: adw::EntryRow = builder.object("name_entry").expect("name entry");
    let exe_row: adw::ActionRow = builder.object("exe_row").expect("executable row");
    let exe_button: gtk::Button = builder.object("exe_button").expect("executable button");
    let save: gtk::Button = builder.object("save_button").expect("save button");
    let danger_group: adw::PreferencesGroup = builder.object("danger_group").expect("danger group");
    let reset_row: adw::ActionRow = builder.object("reset_row").expect("reset row");
    let reset: gtk::Button = builder.object("reset_button").expect("reset button");
    let remove_row: adw::ActionRow = builder.object("remove_row").expect("remove row");
    let remove: gtk::Button = builder.object("remove_button").expect("remove button");
    let edit_toast: adw::ToastOverlay = builder.object("edit_toast").expect("edit toast");
    let name_prompt_toast: Rc<RefCell<Option<adw::Toast>>> = Rc::new(RefCell::new(None));

    let title = tr_args("Edit {name}", &[("name", &game.name)]);
    dialog.set_title(&title);
    edit_title.set_title(&title);
    refresh_edit_banner(&banner, game);
    details_group.set_title(&tr("Game details"));
    name_entry.set_title(&tr("Game name"));
    name_entry.set_text(&game.name);
    exe_row.set_title(&tr("Executable"));
    exe_row.set_subtitle(&game.exe);
    exe_button.set_label(&tr("Choose…"));
    match_group.set_title(&tr("Steam match"));
    match_group.set_description(Some(&tr(
        "Used for the official artwork and Steam details.",
    )));
    match_row.set_title(&tr("Steam match"));
    match_row.set_subtitle(&tr("Loading…"));
    match_button.set_label(&tr("Change…"));
    save.set_label(&tr("Save changes"));
    danger_group.set_title(&tr("Danger zone"));
    reset_row.set_title(&tr("Reset to official Steam artwork"));
    reset_row.set_subtitle(&tr(
        "Replaces the current artwork with Steam's official images.",
    ));
    reset.set_label(&tr("Reset"));
    remove_row.set_title(&tr("Remove from Steam"));
    remove_row.set_subtitle(&tr("Deletes the shortcut and its artwork."));
    remove.set_label(&tr("Remove"));

    save.set_visible(false);
    let save_busy = ui_common::BusyButton::new(&save);
    let remove_busy = ui_common::BusyButton::new(&remove);
    let match_busy = ui_common::BusyButton::new(&match_button);
    let set_edit_busy: Rc<dyn Fn(bool)> = {
        let name_entry = name_entry.clone();
        let exe_button = exe_button.clone();
        let reset = reset.clone();
        let save = save.clone();
        let remove = remove.clone();
        let match_button = match_button.clone();
        Rc::new(move |busy: bool| {
            name_entry.set_sensitive(!busy);
            exe_button.set_sensitive(!busy);
            reset.set_sensitive(!busy);
            save.set_sensitive(!busy);
            remove.set_sensitive(!busy);
            match_button.set_sensitive(!busy);
        })
    };

    // The match the Edit sheet is currently resolved to. Shown under the
    // match row with its release year; changing it here applies straight
    // away (the name/exe Save button only governs the text fields).
    let current_match_id: Rc<RefCell<Option<u64>>> = Rc::new(RefCell::new(None));
    {
        let game_for_load = game.clone();
        let match_row = match_row.clone();
        let current_match_id = current_match_id.clone();
        let dialog_for_load = dialog.clone();
        ui_common::run_async(
            move || {
                let id = steam::store_appid_for(&game_for_load)?;
                let label = artwork::app_details(id)
                    .map(|details| details.display_label())
                    .unwrap_or_else(|| id.to_string());
                Some((id, label))
            },
            move |result| {
                match result {
                    Some((id, label)) => {
                        current_match_id.replace(Some(id));
                        match_row.set_subtitle(&label);
                    }
                    None => match_row.set_subtitle(&tr("No match")),
                }
                ui_common::fit_dialog_to_content_later(&dialog_for_load);
            },
        );
    }

    // The Steam match picker: search by name, pick the right game. Applying
    // writes the explicit match override first, then refreshes the official
    // artwork (and applies it live when Steam runs with live artwork on) so
    // the sheet banner and the library follow the new game immediately.
    let open_match_picker_fn: Rc<dyn Fn(String)> = {
        let refs = refs.clone();
        let dialog = dialog.clone();
        let game = game.clone();
        let match_row = match_row.clone();
        let current_match_id = current_match_id.clone();
        let set_edit_busy = set_edit_busy.clone();
        let match_busy = match_busy.clone();
        let match_button = match_button.clone();
        let banner = banner.clone();
        let toast_prompt = edit_toast.clone();
        let name_prompt_entry = name_entry.clone();
        let name_prompt_slot = name_prompt_toast.clone();
        Rc::new(move |query: String| {
            let previous_subtitle = match_row
                .subtitle()
                .map(|value| value.to_string())
                .unwrap_or_default();
            let previous_id = *current_match_id.borrow();
            let refs_pick = refs.clone();
            let game_pick = game.clone();
            let match_row_pick = match_row.clone();
            let current_pick = current_match_id.clone();
            let set_busy_pick = set_edit_busy.clone();
            let match_busy_pick = match_busy.clone();
            let match_button_pick = match_button.clone();
            let banner_pick = banner.clone();
            let toast_prompt_pick = toast_prompt.clone();
            let name_prompt_entry_pick = name_prompt_entry.clone();
            let name_prompt_slot_pick = name_prompt_slot.clone();
            let confirm_dialog = dialog.clone();
            let on_pick: Rc<dyn Fn(artwork::SearchResult)> = Rc::new(move |picked| {
                if previous_id == Some(picked.id) {
                    return;
                }
                let apply_pick: Rc<dyn Fn(artwork::SearchResult)> = {
                    let refs_apply = refs_pick.clone();
                    let game_apply = game_pick.clone();
                    let match_row_apply = match_row_pick.clone();
                    let current_apply = current_pick.clone();
                    let set_busy_apply = set_busy_pick.clone();
                    let match_busy_apply = match_busy_pick.clone();
                    let match_button_apply = match_button_pick.clone();
                    let banner_apply = banner_pick.clone();
                    let toast_prompt_apply = toast_prompt_pick.clone();
                    let name_prompt_entry_apply = name_prompt_entry_pick.clone();
                    let name_prompt_slot_apply = name_prompt_slot_pick.clone();
                    let previous_subtitle_apply = previous_subtitle.clone();
                    Rc::new(move |picked: artwork::SearchResult| {
                        let label = picked.display_label();
                        match_row_apply.set_subtitle(&label);
                        current_apply.replace(Some(picked.id));
                        set_busy_apply(true);
                        match_busy_apply.set_busy(true);
                        let work_game = game_apply.clone();
                        let game_done = game_apply.clone();
                        let work_id = picked.id;
                        let refs_done = refs_apply.clone();
                        let match_row_done = match_row_apply.clone();
                        let current_done = current_apply.clone();
                        let set_busy_done = set_busy_apply.clone();
                        let match_busy_done = match_busy_apply.clone();
                        let match_button_done = match_button_apply.clone();
                        let banner_done = banner_apply.clone();
                        let toast_prompt_done = toast_prompt_apply.clone();
                        let name_prompt_entry_done = name_prompt_entry_apply.clone();
                        let name_prompt_slot_done = name_prompt_slot_apply.clone();
                        let label_done = label.clone();
                        let previous_subtitle_done = previous_subtitle_apply.clone();
                        ui_common::run_async(
                            move || -> Result<(Vec<String>, Option<bool>), String> {
                                steam::set_store_appid(work_game.appid, Some(work_id))
                                    .map_err(|error| error.to_string())?;
                                steam::set_match_override(work_game.appid, Some(work_id))
                                    .map_err(|error| error.to_string())?;
                                let messages = artwork::ensure_artwork(&work_game, true);
                                let live = if live_artwork::enabled()
                                    && nonsteam_core::paths::steam_running()
                                {
                                    match live_artwork::apply_game(&work_game) {
                                        Ok(applied) if applied > 0 => Some(true),
                                        Ok(_) => None,
                                        Err(_) => Some(false),
                                    }
                                } else {
                                    None
                                };
                                Ok((messages, live))
                            },
                            move |result| {
                                match_busy_done.set_busy(false);
                                set_busy_done(false);
                                // The clicked Change button was disabled while
                                // the apply ran, which dropped focus out of
                                // the sheet and with it the stock Escape
                                // shortcut. Hand focus back once the controls
                                // are usable again.
                                if match_button_done.is_mapped() {
                                    match_button_done.grab_focus();
                                }
                                match result {
                                    Ok((messages, live)) => {
                                        let fatal = messages
                                            .iter()
                                            .find(|line| {
                                                *line == "Steam installation not found"
                                                    || *line == "No Steam user config found"
                                            })
                                            .cloned();
                                        let failed = messages.iter().any(|line| {
                                            line.contains(": FAIL") || line.ends_with(": no source")
                                        });
                                        let text = if let Some(fatal) = fatal {
                                            tr(&fatal)
                                        } else if failed {
                                            tr_args(
                                                "Match changed to {name}, but some artwork couldn't be downloaded.",
                                                &[("name", &label_done)],
                                            )
                                        } else {
                                            match live {
                                                Some(true) => tr_args(
                                                    "Match changed to {name}. Artwork applied live.",
                                                    &[("name", &label_done)],
                                                ),
                                                Some(false) => tr_args(
                                                    "Match changed to {name}. Restart Steam to see the artwork.",
                                                    &[("name", &label_done)],
                                                ),
                                                None => tr_args(
                                                    "Match changed to {name}. Official artwork refreshed.",
                                                    &[("name", &label_done)],
                                                ),
                                            }
                                        };
                                        refresh_edit_banner(&banner_done, &game_done);
                                        library::refresh(&refs_done);
                                        show_result_then_name_prompt(
                                            &toast_prompt_done,
                                            &text,
                                            &name_prompt_entry_done,
                                            &name_prompt_slot_done,
                                        );
                                    }
                                    Err(error) => {
                                        match_row_done.set_subtitle(&previous_subtitle_done);
                                        current_done.replace(previous_id);
                                        crate::toast_in_context(
                                            &refs_done,
                                            &tr_args(
                                                "Couldn't change the match: {error}",
                                                &[("error", &error)],
                                            ),
                                        );
                                    }
                                }
                            },
                        );
                    })
                };
                // Switching the matched game replaces all official artwork
                // and discards the variants picked by hand, so ask first.
                let picked_for_alert = picked.clone();
                let alert = adw::AlertDialog::builder()
                    .heading(tr("Change Steam match?"))
                    .body(tr(
                        "The new game's official artwork replaces the current artwork. Artwork you picked by hand is reset, and switching back will not restore it.",
                    ))
                    .build();
                alert.add_response("cancel", &tr("Cancel"));
                alert.add_response("change", &tr("Change"));
                alert.set_response_appearance("change", adw::ResponseAppearance::Destructive);
                alert.set_default_response(Some("cancel"));
                alert.set_close_response("cancel");
                let apply_for_response = apply_pick.clone();
                alert.connect_response(None, move |_, response| {
                    if response == "change" {
                        (apply_for_response)(picked_for_alert.clone());
                    }
                });
                crate::track_dialog(alert.upcast_ref());
                alert.present(Some(&confirm_dialog));
            });
            crate::match_picker::open_match_picker(&refs, &dialog, &query, previous_id, on_pick);
        })
    };
    match_button.connect_clicked({
        let name_entry = name_entry.clone();
        let game = game.clone();
        let open_match_picker_fn = open_match_picker_fn.clone();
        move |_| {
            let typed = name_entry.text().trim().to_string();
            let query = if typed.is_empty() {
                game.name.clone()
            } else {
                typed
            };
            open_match_picker_fn(query);
        }
    });

    // One handler decided at click time: after a key is saved in the stacked
    // setup dialog the same card opens the variant editor, and the edit
    // sheet underneath keeps any half typed name and app ID throughout.
    let refs_for_artwork = refs.clone();
    let game_for_artwork = game.clone();
    let dialog_for_artwork = dialog.clone();
    let banner_for_artwork = banner.clone();
    let edit_toast_for_button = edit_toast.clone();
    banner.connect_clicked(move || {
        if sgdb::has_key() {
            let _ = open_variant_editor_for_edit(
                &refs_for_artwork,
                &game_for_artwork,
                &banner_for_artwork,
                &edit_toast_for_button,
            );
        } else {
            let dialog_for_refresh = dialog_for_artwork.clone();
            let edit_toast_for_saved = edit_toast_for_button.clone();
            crate::setup_dialog::open_setup_dialog(
                &refs_for_artwork,
                &dialog_for_artwork,
                move || {
                    ui_common::fit_dialog_to_content_later(&dialog_for_refresh);
                },
                move || {
                    edit_toast_for_saved
                        .add_toast(ui_common::new_toast(&tr("SteamGridDB API key saved")));
                },
            );
        }
    });

    let refs_for_reset = refs.clone();
    let game_for_reset = game.clone();
    let dialog_for_reset = dialog.clone();
    reset.connect_clicked(move |_| {
        confirm_reset(&refs_for_reset, &game_for_reset, &dialog_for_reset);
    });

    let refs_for_remove = refs.clone();
    let game_for_remove = game.clone();
    let dialog_for_remove = dialog.clone();
    let remove_busy_for_click = remove_busy.clone();
    let set_busy_for_remove = set_edit_busy.clone();
    remove.connect_clicked(move |_| {
        confirm_remove(
            &refs_for_remove,
            &game_for_remove,
            &dialog_for_remove,
            &remove_busy_for_click,
            &set_busy_for_remove,
        );
    });

    let chosen_exe: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    let apply_exe: Rc<dyn Fn(PathBuf)> = {
        let chosen_exe = chosen_exe.clone();
        let exe_row = exe_row.clone();
        let dialog = dialog.clone();
        let save = save.clone();
        let name_entry = name_entry.clone();
        let original_name = game.name.clone();
        let original_exe = game.exe.clone();
        Rc::new(move |path: PathBuf| {
            // A shortcut file (.desktop, .url, .lnk) is not the game itself:
            // edit the executable it launches instead.
            let path = shortcut::target(&path).unwrap_or(path);
            exe_row.set_subtitle(&path.to_string_lossy());
            chosen_exe.replace(Some(path));
            let dirty = exe_dirty(&chosen_exe, &original_exe) || {
                let current = name_entry.text().trim().to_string();
                !current.is_empty() && current != original_name
            };
            if save.is_visible() != dirty {
                save.set_visible(dirty);
                ui_common::fit_dialog_to_content_later(&dialog);
            }
        })
    };
    exe_button.connect_clicked({
        let apply_exe = apply_exe.clone();
        let parent_window = refs.window.clone();
        move |_| {
            let chooser = gtk::FileDialog::builder()
                .title(tr("Select the game executable"))
                .build();
            let apply_exe = apply_exe.clone();
            chooser.open(
                Some(&parent_window),
                None::<&gtk::gio::Cancellable>,
                move |result| {
                    if let Ok(file) = result
                        && let Some(path) = file.path()
                    {
                        apply_exe(path);
                    }
                },
            );
        }
    });
    {
        let apply_exe = apply_exe.clone();
        let edit_toast_for_drop = edit_toast.clone();
        let drop_exe: Rc<dyn Fn(PathBuf)> = {
            let edit_toast = edit_toast.clone();
            Rc::new(move |path| {
                apply_exe(path);
                add_dialog::note_drop_hint(&edit_toast);
            })
        };
        let drop_token = crate::drop::push_receiver(drop_exe);
        crate::drop::register_veil(&dialog);
        #[cfg(not(windows))]
        crate::drop::install_target(&dialog);
        let edit_toast_for_close = edit_toast_for_drop;
        let veil = dialog.clone();
        dialog.connect_closed(move |_| {
            crate::drop::pop_receiver(drop_token);
            crate::drop::unregister_veil(&veil);
            let _ = &edit_toast_for_close;
        });
    }
    let update_save = {
        let save = save.clone();
        let name_entry = name_entry.clone();
        let chosen_exe = chosen_exe.clone();
        let original_name = game.name.clone();
        let dialog_for_update = dialog.clone();
        let original_exe = game.exe.clone();
        Rc::new(move || {
            let current_name = name_entry.text().trim().to_string();
            let dirty = (!current_name.is_empty() && current_name != original_name)
                || exe_dirty(&chosen_exe, &original_exe);
            if save.is_visible() != dirty {
                save.set_visible(dirty);
                ui_common::fit_dialog_to_content_later(&dialog_for_update);
            }
        })
    };
    name_entry.connect_changed({
        let update_save = update_save.clone();
        move |_| update_save()
    });
    update_save();

    let dialog_for_save = dialog.clone();
    let refs_for_save = refs.clone();
    let game_for_save = game.clone();
    let edit_toast_for_save = edit_toast.clone();
    let chosen_exe = chosen_exe.clone();
    let name_entry_for_prompt = name_entry.clone();
    let name_entry = name_entry.clone();
    let save_busy_for_click = save_busy.clone();
    let set_busy_for_save = set_edit_busy.clone();
    save.connect_clicked(move |_| {
        let new_name = name_entry.text().trim().to_string();
        if new_name.is_empty() {
            edit_toast_for_save
                .add_toast(ui_common::new_toast(&tr("The game name cannot be empty.")));
            return;
        }
        let new_exe = chosen_exe.borrow().clone();
        let exe_changed = exe_dirty(&chosen_exe, &game_for_save.exe);
        let name_changed = new_name != game_for_save.name;
        if !(name_changed || exe_changed) {
            dialog_for_save.close();
            return;
        }
        let exe_text = new_exe
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        if nonsteam_core::paths::steam_running()
            && !nonsteam_core::live_artwork::enabled()
        {
            crate::toast_enable_live(
                &refs_for_save,
                &edit_toast_for_save,
                Some(&dialog_for_save),
                &tr("Steam is running. Close it first or enable live artwork in Preferences."),
            );
            return;
        }

        set_busy_for_save(true);
        save_busy_for_click.set_busy(true);
        let work_game = game_for_save.clone();
        let work_name = new_name.clone();
        let work_exe = exe_text.clone();
        let refs_done = refs_for_save.clone();
        let dialog_done = dialog_for_save.clone();
        let save_busy_done = save_busy_for_click.clone();
        let set_busy_done = set_busy_for_save.clone();
        ui_common::run_async(
            move || -> Result<String, String> {
                if nonsteam_core::paths::steam_running() {
                    if !nonsteam_core::live_artwork::enabled() {
                        return Err(tr(
                            "Steam is running. Close it first or enable live artwork in Preferences.",
                        ));
                    }
                    if !nonsteam_core::live_artwork::probe() {
                        return Err(tr(
                            "Steam is running without live artwork. Restart Steam once or close it first.",
                        ));
                    }
                    nonsteam_core::live_artwork::update_shortcut_live(
                        work_game.appid,
                        name_changed.then_some(work_name.as_str()),
                        exe_changed.then_some(work_exe.as_deref().unwrap_or_default()),
                    )
                    .map_err(|error| error.to_string())?;
                    if name_changed {
                        let _ = steam::set_store_appid(work_game.appid, None);
                        let _ = steam::set_match_override(work_game.appid, None);
                    }
                    if let Some(root) = nonsteam_core::paths::steam_root()
                        && let Some(config) = nonsteam_core::paths::config_dir(&root, None)
                    {
                        let shortcuts_path = config.join("shortcuts.vdf");
                        let new_exe_wait = exe_changed.then(|| work_exe.clone().unwrap_or_default());
                        for _ in 0..30 {
                            if let Ok(entries) = steam::read_shortcuts(&shortcuts_path)
                                && entries.iter().any(|(id, map)| {
                                    if *id != work_game.appid {
                                        return false;
                                    }
                                    let name_ok = !name_changed
                                        || map
                                            .get("AppName")
                                            .and_then(|value| value.as_str())
                                            .is_some_and(|value| value == work_name);
                                    let exe_ok = new_exe_wait.as_deref().is_none_or(|exe| {
                                        map.get("Exe")
                                            .and_then(|value| value.as_str())
                                            .map(|value| value.trim_matches('"'))
                                            .is_some_and(|value| value == exe)
                                    });
                                    name_ok && exe_ok
                                })
                            {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                    }
                } else {
                    let result = steam::update_game(
                        &work_game,
                        name_changed.then_some(work_name.as_str()),
                        work_exe.as_deref(),
                    );
                    if !result.ok {
                        return Err(result.message);
                    }
                }
                Ok(if name_changed && !exe_changed {
                    tr_args("Renamed to {name}.", &[("name", &work_name)])
                } else if exe_changed && !name_changed {
                    tr("Executable changed.").to_string()
                } else {
                    tr("Changes saved.").to_string()
                })
            },
            move |result| match result {
                Ok(text) => {
                    dialog_done.close();
                    ui_common::toast(&refs_done.toast, &text);
                    library::refresh(&refs_done);
                }
                Err(error) => {
                    save_busy_done.set_busy(false);
                    set_busy_done(false);
                    crate::toast_in_context(&refs_done, &error);
                }
            },
        );
    });

    #[cfg(debug_assertions)]
    if let Ok(query) = std::env::var("NONSTEAM_TEST_OPEN_MATCH_PICKER") {
        let open = open_match_picker_fn.clone();
        gtk::glib::timeout_add_seconds_local_once(1, move || open(query));
    }

    install_edit_escape(&dialog, &refs.window);
    crate::present_dialog("edit", &dialog, &refs.window);
    ui_common::fit_dialog_to_content_later(&dialog);
    // Start on the artwork banner so its Edit hover overlay is visible from
    // the keyboard focus alone; it hides again when focus moves elsewhere.
    let banner_focus = banner.button();
    let banner_focus_attempts = Rc::new(Cell::new(0u32));
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
        if banner_focus.is_mapped() {
            banner_focus.grab_focus();
            return gtk::glib::ControlFlow::Break;
        }
        banner_focus_attempts.set(banner_focus_attempts.get() + 1);
        if banner_focus_attempts.get() >= 20 {
            gtk::glib::ControlFlow::Break
        } else {
            gtk::glib::ControlFlow::Continue
        }
    });

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_VARIANTS").is_some() {
        let refs = refs.clone();
        let game = game.clone();
        let edit_toast = edit_toast.clone();
        gtk::glib::timeout_add_seconds_local_once(1, move || {
            let _ = open_variant_editor_for_edit(&refs, &game, &banner, &edit_toast);
        });
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_RESET").is_some() {
        let reset = reset.clone();
        gtk::glib::timeout_add_seconds_local_once(2, move || reset.emit_clicked());
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_EDIT_TOAST").is_some() {
        let edit_toast = edit_toast.clone();
        gtk::glib::timeout_add_seconds_local_once(2, move || {
            edit_toast.add_toast(ui_common::new_toast("Toast inside the sheet"));
        });
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_NAME_PROMPT").is_some() {
        let edit_toast = edit_toast.clone();
        let name_entry = name_entry_for_prompt.clone();
        let name_prompt_toast = name_prompt_toast.clone();
        gtk::glib::timeout_add_seconds_local_once(2, move || {
            show_result_then_name_prompt(
                &edit_toast,
                "Steam match changed.",
                &name_entry,
                &name_prompt_toast,
            );
        });
    }
}

/// The file the edit sheet's preview well shows: the hero banner when it
/// exists, otherwise the wide capsule, with the game's own paths as a
/// fallback for layouts predating those filenames.
fn edit_preview_path(game: &steam::LibraryGame) -> Option<std::path::PathBuf> {
    if let Some(root) = nonsteam_core::paths::steam_root()
        && let Some(config) = nonsteam_core::paths::config_dir(&root, None)
    {
        let grid = nonsteam_core::paths::grid_dir(&config);
        let hero = grid.join(format!("{}_hero.png", game.appid));
        if hero.is_file() {
            return Some(hero);
        }
        let wide = grid.join(format!("{}.png", game.appid));
        if wide.is_file() {
            return Some(wide);
        }
    }
    game.hero
        .as_ref()
        .or(game.wide.as_ref())
        .filter(|path| path.is_file())
        .cloned()
}

/// Reload the edit sheet banner from disk, bypassing the path-keyed texture
/// cache: after the variant editor saves over the same file path, the cache
/// would otherwise hand back the old texture. Without any artwork the banner
/// shows the shared placeholder.
fn refresh_edit_banner(banner: &crate::art_card::ArtCard, game: &steam::LibraryGame) {
    let texture = edit_preview_path(game)
        .and_then(|path| gtk::gdk::Texture::from_file(&gtk::gio::File::for_path(&path)).ok());
    match texture {
        Some(texture) => banner.show_texture(Some(&texture)),
        None => banner.show_placeholder(&game.name),
    }
}

/// Open the variant editor wired to the edit sheet banner behind it: picking a
/// hero or wide variant live-updates the banner, and closing the editor
/// refreshes the banner from disk (new files after a save, original files
/// after a cancel).
fn open_variant_editor_for_edit(
    refs: &Rc<UiRefs>,
    game: &steam::LibraryGame,
    banner: &crate::art_card::ArtCard,
    toast_after: &adw::ToastOverlay,
) -> adw::Dialog {
    let generation = Rc::new(Cell::new(0u64));
    let on_picked: ArtworkPickedFn = {
        let banner = banner.clone();
        let generation = generation.clone();
        Rc::new(move |key: &str, url: &str| {
            if key != "hero" && key != "wide" {
                return;
            }
            let gen_id = generation.get() + 1;
            generation.set(gen_id);
            let banner = banner.clone();
            let generation = generation.clone();
            ui_common::load_texture_async(url.to_string(), move |texture| {
                if generation.get() != gen_id {
                    return;
                }
                if let Some(texture) = texture {
                    banner.show_texture(Some(&texture));
                }
            });
        })
    };
    let editor = open_variant_editor(refs, game, on_picked, toast_after);
    let banner = banner.clone();
    let game = game.clone();
    let generation = generation.clone();
    editor.connect_closed(move |_| {
        generation.set(generation.get() + 1);
        refresh_edit_banner(&banner, &game);
    });
    editor
}

/// The artwork already on disk for this game, by slot key: the paths the
/// library listing found in the grid directory, plus the standard PNG
/// filenames this app writes there (which also covers a save made earlier
/// in the same edit session, before the listing is refreshed).
fn existing_artwork_urls(game: &steam::LibraryGame) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut insert_path = |key: &str, path: &std::path::Path| {
        if path.is_file() {
            out.insert(key.to_string(), path.to_string_lossy().into_owned());
        }
    };
    if let Some(path) = &game.wide {
        insert_path("wide", path);
    }
    if let Some(path) = &game.portrait {
        insert_path("portrait", path);
    }
    if let Some(path) = &game.hero {
        insert_path("hero", path);
    }
    insert_path("icon", &game.icon);
    if let Some(root) = nonsteam_core::paths::steam_root()
        && let Some(config) = nonsteam_core::paths::config_dir(&root, None)
    {
        let grid = nonsteam_core::paths::grid_dir(&config);
        for (key, filename) in [
            ("wide", format!("{}.png", game.appid)),
            ("portrait", format!("{}p.png", game.appid)),
            ("hero", format!("{}_hero.png", game.appid)),
            ("logo", format!("{}_logo.png", game.appid)),
            ("icon", format!("{}_icon.png", game.appid)),
        ] {
            let path = grid.join(filename);
            if path.is_file() {
                out.entry(key.to_string())
                    .or_insert_with(|| path.to_string_lossy().into_owned());
            }
        }
    }
    out
}

/// Escape closes the Edit sheet from anywhere while it is the top dialog,
/// including after a child dialog (the match picker) closed while a busy
/// operation had disabled the focused control. Child dialogs are tracked
/// above this one, so the guard leaves Escape to them. The sheet is drawn in
/// the shared main window and can lose widget focus to it, so the controller
/// is attached to both the sheet content and the window.
fn install_edit_escape(dialog: &adw::Dialog, window: &adw::ApplicationWindow) {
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
        keys.connect_key_pressed(move |_, key, _, state| {
            if key != gtk::gdk::Key::Escape
                || state.intersects(
                    gtk::gdk::ModifierType::CONTROL_MASK
                        | gtk::gdk::ModifierType::ALT_MASK
                        | gtk::gdk::ModifierType::META_MASK,
                )
            {
                return gtk::glib::Propagation::Proceed;
            }
            let Some(dialog) = dialog_weak.upgrade() else {
                return gtk::glib::Propagation::Proceed;
            };
            if !crate::dialog_is_top(&dialog) {
                return gtk::glib::Propagation::Proceed;
            }
            dialog.close();
            gtk::glib::Propagation::Stop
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

fn confirm_reset(refs: &Rc<UiRefs>, game: &steam::LibraryGame, parent: &adw::Dialog) {
    let alert = adw::AlertDialog::builder()
        .heading(tr_args(
            "Reset the artwork for {name}?",
            &[("name", &game.name)],
        ))
        .body(tr(
            "Steam's official images replace the current artwork, including any you picked by hand. This cannot be undone.",
        ))
        .build();
    alert.add_response("cancel", &tr("Cancel"));
    alert.add_response("reset", &tr("Reset"));
    alert.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    let refs = refs.clone();
    let game = game.clone();
    alert.connect_response(None, move |_, response| {
        if response != "reset" {
            return;
        }
        crate::refresh_artwork(&refs, &game);
    });
    crate::track_dialog(alert.upcast_ref());
    alert.present(Some(parent));
}

fn confirm_remove(
    refs: &Rc<UiRefs>,
    game: &steam::LibraryGame,
    parent: &adw::Dialog,
    remove_busy: &ui_common::BusyButton,
    set_busy: &Rc<dyn Fn(bool)>,
) {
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
    let remove_busy = remove_busy.clone();
    let set_busy = set_busy.clone();
    alert.connect_response(None, move |_, response| {
        if response != "remove" {
            return;
        }
        set_busy(true);
        remove_busy.set_busy(true);
        let refs_done = refs.clone();
        let dialog_done = dialog.clone();
        let remove_busy_done = remove_busy.clone();
        let set_busy_done = set_busy.clone();
        let work_game = game.clone();
        ui_common::run_async(
            move || -> Result<String, String> {
                let root = nonsteam_core::paths::steam_root()
                    .ok_or_else(|| tr("Steam installation not found"))?;
                if nonsteam_core::paths::steam_running() {
                    if !nonsteam_core::live_artwork::enabled() {
                        return Err(tr(
                            "Steam is running. Close it first or enable live artwork in Preferences.",
                        ));
                    }
                    if !nonsteam_core::live_artwork::probe() {
                        return Err(tr(
                            "Steam is running without live artwork. Restart Steam once or close it first.",
                        ));
                    }
                    nonsteam_core::live_artwork::remove_shortcut_live(work_game.appid)
                        .map_err(|error| error.to_string())?;
                    let config = nonsteam_core::paths::config_dir(&root, None)
                        .ok_or_else(|| tr("No Steam user config found"))?;
                    let shortcuts_path = config.join("shortcuts.vdf");
                    for _ in 0..30 {
                        if let Ok(entries) = steam::read_shortcuts(&shortcuts_path)
                            && !entries.iter().any(|(id, _)| *id == work_game.appid)
                        {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    steam::remove_grid_assets(&nonsteam_core::paths::grid_dir(&config), work_game.appid)
                        .map_err(|error| error.to_string())?;
                    return Ok(work_game.name.clone());
                }
                let result = steam::delete_game_full(&root, None, work_game.appid, &work_game.name)
                    .map_err(|error| error.to_string())?;
                Ok(result.name)
            },
            move |result| match result {
                Ok(name) => {
                    let text = tr_args("Removed {name} from Steam.", &[("name", &name)]);
                    dialog_done.close();
                    ui_common::toast(&refs_done.toast, &text);
                    library::refresh(&refs_done);
                }
                Err(error) => {
                    remove_busy_done.set_busy(false);
                    set_busy_done(false);
                    crate::toast_in_context(&refs_done, &error);
                }
            },
        );
    });
    crate::track_dialog(alert.upcast_ref());
    alert.present(Some(parent));
}

/// Show the match result first, then the rename prompt after that toast has
/// been dismissed by its normal timeout or by the user. AdwToastOverlay
/// stacks new toasts at once, so chaining on `dismissed` is what keeps the
/// two messages sequential instead of appearing together.
fn show_result_then_name_prompt(
    toast: &adw::ToastOverlay,
    text: &str,
    name_entry: &adw::EntryRow,
    slot: &Rc<RefCell<Option<adw::Toast>>>,
) {
    let result = ui_common::new_toast(text);
    let toast_for_done = toast.clone();
    let entry_for_done = name_entry.clone();
    let slot_for_done = slot.clone();
    result.connect_dismissed(move |_| {
        show_name_prompt(&toast_for_done, &entry_for_done, &slot_for_done);
    });
    toast.add_toast(result);
}

/// Ask about the name after the Steam match changed. Stock AdwBanner has a
/// single action and no dismiss button, so this uses a persistent stock
/// AdwToast inside the Edit dialog instead: its action button changes the
/// name and its built-in close button dismisses the prompt.
fn show_name_prompt(
    toast: &adw::ToastOverlay,
    name_entry: &adw::EntryRow,
    slot: &Rc<RefCell<Option<adw::Toast>>>,
) {
    if let Some(previous) = slot.borrow_mut().take() {
        previous.dismiss();
    }
    let prompt = adw::Toast::new(&tr("Game changed. Change the name too?"));
    prompt.set_button_label(Some(&tr("Change name")));
    prompt.set_timeout(0);
    prompt.set_priority(adw::ToastPriority::High);
    let entry = name_entry.clone();
    prompt.connect_button_clicked(move |toast| {
        entry.grab_focus();
        toast.dismiss();
    });
    slot.borrow_mut().replace(prompt.clone());
    toast.add_toast(prompt);
}

fn open_variant_editor(
    refs: &Rc<UiRefs>,
    game: &steam::LibraryGame,
    on_artwork_picked: ArtworkPickedFn,
    toast_after: &adw::ToastOverlay,
) -> adw::Dialog {
    let builder = ui_builder("variant-editor");
    let dialog: adw::Dialog = builder.object("variant_dialog").expect("variant dialog");
    ui_common::register_dialog_host_window(&dialog, &refs.window);
    let variant_nav: adw::NavigationView =
        builder.object("variant_nav").expect("variant navigation");
    let variant_title: adw::WindowTitle = builder.object("variant_title").expect("variant title");
    let intro_group: adw::PreferencesGroup = builder.object("intro_group").expect("intro group");
    let slots_host: gtk::Box = builder.object("slots_host").expect("slots host");
    let slots_grid = artwork_ui::SlotGrid::new();
    slots_host.append(&slots_grid);
    let status: gtk::Label = builder.object("status_label").expect("status label");
    let apply: gtk::Button = builder.object("apply_button").expect("apply button");

    let slot_cards: Rc<RefCell<Vec<gtk::Button>>> = Rc::new(RefCell::new(Vec::new()));
    crate::flow_keys::install_grid_arrow_keys(&slots_grid, slot_cards.clone());

    dialog.set_title(&tr("Artwork"));
    variant_title.set_title(&tr("Artwork"));
    intro_group.set_title(&game.name);
    intro_group.set_description(Some(&tr(
        "This is what Steam uses now. Click a card to change only that artwork.",
    )));
    status.set_label("");
    apply.set_label(&tr("Save changes"));
    apply.set_sensitive(false);
    let apply_busy = ui_common::BusyButton::new(&apply);

    let choices = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
    let catalog = Rc::new(RefCell::new(None::<ArtworkCatalog>));
    let status_for_load = status.clone();
    let game_for_load = game.clone();
    let catalog_for_load = catalog.clone();
    let apply_for_load = apply.clone();
    let choices_for_load = choices.clone();
    let dialog_for_load = dialog.clone();
    // Draw the cards straight away, before the catalog answers: each slot
    // keeps its final size with a spinner in the well, so the dialog opens
    // once at its final layout and the catalog arriving only swaps the well
    // contents, never the height or the visible structure. The cards are
    // never rebuilt; their buttons stay the same widgets for the dialog's
    // lifetime, so focus and the sheet's Escape shortcut are never disturbed.
    let card_handles: Rc<RefCell<Vec<artwork_ui::SlotCard>>> = Rc::new(RefCell::new(Vec::new()));
    // A picker opened while the network catalog is still loading starts in
    // its loading state; the catalog callback fills it when the answer lands.
    let pending_picker: Rc<RefCell<Option<artwork_ui::PickerPageHandle>>> =
        Rc::new(RefCell::new(None));
    {
        let mut built = Vec::new();
        for (index, spec) in artwork_ui::slot_specs().iter().enumerate() {
            let key = spec.key.to_string();
            let catalog_for_card = catalog.clone();
            let choices_for_card = choices.clone();
            let parent_for_card = dialog.clone();
            let navigation_for_card = variant_nav.clone();
            let apply_for_card = apply.clone();
            let card = artwork_ui::slot_card(spec.key, {
                let key = key.clone();
                let catalog = catalog_for_card;
                let choices = choices_for_card;
                let parent = parent_for_card;
                let navigation = navigation_for_card.clone();
                let apply = apply_for_card;
                let handles = card_handles.clone();
                let on_artwork_picked = on_artwork_picked.clone();
                let game_for_preview = game.clone();
                let game_for_picker = game.clone();
                let pending_picker = pending_picker.clone();
                move || {
                    // A pick made in this session wins; otherwise the saved
                    // tag of the applied grid file identifies its variant in
                    // the catalog by hash, regardless of listing order.
                    let current = if let Some(url) = choices.borrow().get(&key) {
                        Some(artwork_ui::PickerCurrent::from_url(url))
                    } else {
                        let mut saved = artwork_ui::PickerCurrent::default();
                        if let Some(tag) = artwork::load_artwork_tags(game_for_picker.appid)
                            .get(&key)
                            .copied()
                        {
                            saved.add_tag(tag);
                        }
                        if let Some(url) =
                            artwork::load_artwork_sources(game_for_picker.appid).get(&key)
                        {
                            saved.add_url(url);
                        }
                        (!saved.is_empty()).then_some(saved)
                    };
                    let catalog_snapshot = catalog.borrow().clone();
                    let on_pick: Rc<dyn Fn(String)> = {
                        let choices = choices.clone();
                        let catalog = catalog.clone();
                        let handles = handles.clone();
                        let on_artwork_picked = on_artwork_picked.clone();
                        let key = key.clone();
                        let apply = apply.clone();
                        Rc::new(move |url| {
                            let picked_url = url.clone();
                            choices.borrow_mut().insert(key.clone(), url);
                            // Swap this slot's picture to the picked variant
                            // right away, so returning to the artwork dialog
                            // shows the choice instead of the original art.
                            if let Some(card) = handles.borrow().get(index).cloned() {
                                card.show(catalog.borrow().as_ref(), &choices.borrow());
                            }
                            on_artwork_picked(&key, &picked_url);
                            apply.set_sensitive(true);
                        })
                    };
                    // Live-preview browsed variants on this slot's card in
                    // the background artwork dialog; a cancelled preview
                    // restores the confirmed artwork through this callback.
                    let on_preview_change: artwork_ui::PreviewChangeFn = {
                        let handles = handles.clone();
                        let catalog = catalog.clone();
                        let choices = choices.clone();
                        let game = game_for_preview.clone();
                        Rc::new(move |preview_url| {
                            if let Some(card) = handles.borrow().get(index).cloned() {
                                match &preview_url {
                                    Some((thumb, full)) => card.show_preview(thumb, full),
                                    None => {
                                        // Restore what is actually saved for
                                        // this slot (grid files on disk, with
                                        // this session's picks winning), not
                                        // just the Steam catalog fallback.
                                        let mut shown = existing_artwork_urls(&game);
                                        for (key, url) in choices.borrow().iter() {
                                            shown.insert(key.clone(), url.clone());
                                        }
                                        card.show(catalog.borrow().as_ref(), &shown);
                                    }
                                }
                            }
                        })
                    };
                    let picker = artwork_ui::open_picker_page(
                        &navigation,
                        &parent,
                        &key,
                        catalog_snapshot.as_ref(),
                        current,
                        on_pick,
                        on_preview_change,
                        false,
                    );
                    if catalog_snapshot.is_none() {
                        pending_picker.borrow_mut().replace(picker);
                    }
                }
            });
            built.push(card);
        }
        let buttons: Vec<gtk::Button> = built.iter().map(|card| card.button()).collect();
        *slot_cards.borrow_mut() = buttons.clone();
        for button in &buttons {
            slots_grid.add_card(button);
        }
        *card_handles.borrow_mut() = built;
    };
    // Existing artwork from disk shows immediately; the network catalog
    // only fills the remaining slots and offers the SGDB variants. Without
    // this the editor sat on five spinners until the catalog answered even
    // when the artwork was already on disk.
    {
        let initial = existing_artwork_urls(game);
        let handles = card_handles.borrow();
        for (index, spec) in artwork_ui::slot_specs().iter().enumerate() {
            if let Some(path) = initial.get(spec.key)
                && let Some(card) = handles.get(index)
            {
                card.show_url(path);
            }
        }
    }
    let load: Rc<dyn Fn()> = Rc::new(move || {
        let game = game_for_load.clone();
        let catalog_slot = catalog_for_load.clone();
        let parent = dialog_for_load.clone();
        let apply = apply_for_load.clone();
        let choices = choices_for_load.clone();
        let status = status_for_load.clone();
        let handles = card_handles.clone();
        let game_for_done = game.clone();
        let pending_picker = pending_picker.clone();
        ui_common::run_async(
            move || {
                let explicit = steam::match_override(game.appid);
                let requested = explicit.or_else(|| steam::store_appid_for(&game));
                artwork_ui::load_catalog(&game.name, requested, explicit.is_some())
            },
            move |result| {
                let failed = result.is_err();
                let catalog_value = match result {
                    Ok(value) => value,
                    Err(error) => {
                        status.set_label(&tr_args(
                            "Could not load the artwork: {error}",
                            &[("error", &error)],
                        ));
                        // Empty slots at the final layout, not a bare strip:
                        // the status line above carries the error.
                        ArtworkCatalog::default()
                    }
                };
                *catalog_slot.borrow_mut() = Some(catalog_value.clone());
                // Cards start from the artwork already on disk for this
                // game, not from the Steam catalog: a variant saved in an
                // earlier session must still be what the editor opens on,
                // with this session's picks taking precedence once made.
                let mut shown = existing_artwork_urls(&game_for_done);
                for (key, url) in choices.borrow().iter() {
                    shown.insert(key.clone(), url.clone());
                }
                for card in handles.borrow().iter() {
                    card.show(Some(&catalog_value), &shown);
                }
                if !failed {
                    status.set_label("");
                }
                apply.set_sensitive(false);
                if let Some(picker) = pending_picker.borrow_mut().take() {
                    picker.set_catalog(&catalog_value);
                }
                #[cfg(debug_assertions)]
                if let Ok(slot_key) = std::env::var("NONSTEAM_TEST_CLICK_SLOT") {
                    let handles = handles.clone();
                    gtk::glib::timeout_add_seconds_local_once(1, move || {
                        if let Some(index) = artwork_ui::slot_specs()
                            .iter()
                            .position(|spec| spec.key == slot_key)
                            && let Some(card) = handles.borrow().get(index)
                        {
                            card.button().emit_clicked();
                        }
                    });
                }
                #[cfg(debug_assertions)]
                if std::env::var_os("NONSTEAM_TEST_OPEN_PICKER_IN_EDITOR").is_some() {
                    let parent = parent.clone();
                    let catalog_value = catalog_value.clone();
                    gtk::glib::timeout_add_seconds_local_once(1, move || {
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
    });
    load();

    let choices_for_click = choices.clone();
    let catalog_for_click = catalog.clone();
    let game_for_click = game.clone();
    let dialog_for_click = dialog.clone();
    let refs_for_click = refs.clone();
    let toast_after_owned: adw::ToastOverlay = toast_after.clone();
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
        let toast_after_for_cb: adw::ToastOverlay = toast_after_owned.clone();
        let apply_busy_for_cb = apply_busy.clone();
        apply_busy.set_busy(true);
        ui_common::run_async(
            move || -> Result<String, String> {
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
                artwork::remember_artwork_tags(game.appid, &results, &choices_for_work);
                let failures: Vec<String> = results
                    .iter()
                    .filter(|result| !result.error.is_empty())
                    .map(|result| {
                        format!("{}: {}", artwork_ui::slot_label(&result.key), result.error)
                    })
                    .collect();
                if !failures.is_empty() {
                    return Err(failures.join(", "));
                }
                let steam_running = nonsteam_core::paths::steam_running();
                if !steam_running {
                    let icon = grid.join(format!("{}_icon.png", game.appid));
                    let _ = steam::update_shortcut_icon(game.appid, &icon);
                }
                if !live_artwork::enabled() {
                    return Ok(if steam_running {
                        tr("Artwork saved. Restart Steam to see it.")
                    } else {
                        tr("Artwork saved.")
                    });
                }
                if !steam_running {
                    return Ok(tr("Artwork saved."));
                }
                match live_artwork::apply_installed(game.appid, &grid, Some(&only)) {
                    Ok(applied) if applied > 0 => Ok(tr("Artwork applied live.")),
                    Ok(_) => Ok(tr("Artwork saved.")),
                    Err(_) => Ok(tr(
                        "Couldn't apply the artwork live. Restart Steam to see it.",
                    )),
                }
            },
            move |result| match result {
                Ok(message) => {
                    dialog_for_cb.close();
                    ui_common::toast(&toast_after_for_cb, &message);
                    library::refresh(&refs_for_cb);
                }
                Err(error) => {
                    apply_busy_for_cb.set_busy(false);
                    crate::toast_in_context(
                        &refs_for_cb,
                        &tr_args("Couldn't save the artwork: {error}", &[("error", &error)]),
                    );
                }
            },
        );
    });

    if let Some(root) = dialog.child() {
        crate::flow_keys::install_enter_activates_button(&root);
    }
    crate::present_dialog("variants", &dialog, &refs.window);
    dialog
}
