//! Search dialog opened from the Edit sheet to change the Steam match of a
//! shortcut. Results are a card grid, direct name matches first, with the
//! release year on each card so same-named releases can be told apart.

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::artwork;
use std::cell::Cell;
use std::rc::Rc;

use crate::i18n::tr;
use crate::{ui_builder, ui_common};

pub fn open_match_picker(
    _refs: &Rc<crate::UiRefs>,
    parent: &impl IsA<gtk::Widget>,
    initial_query: &str,
    current_id: Option<u64>,
    on_pick: Rc<dyn Fn(artwork::SearchResult)>,
) -> adw::Dialog {
    let builder = ui_builder("match-picker");
    let dialog: adw::Dialog = builder
        .object("match_picker_dialog")
        .expect("match picker dialog");
    let title: adw::WindowTitle = builder
        .object("match_picker_title")
        .expect("match picker title");
    let query_group: adw::PreferencesGroup = builder.object("query_group").expect("query group");
    let results_group: adw::PreferencesGroup =
        builder.object("results_group").expect("results group");
    let query_row: adw::EntryRow = builder.object("query_row").expect("query row");
    let results_spinner: adw::Spinner = builder.object("results_spinner").expect("results spinner");

    dialog.set_title(&tr("Steam match"));
    title.set_title(&tr("Steam match"));
    query_group.set_title(&tr("Search Steam"));
    query_group.set_description(Some(&tr(
        "Type a game name and press Enter to search the Steam store.",
    )));
    query_row.set_title(&tr("Game name"));
    ui_common::retarget_apply_button(&query_row, "system-search-symbolic", &tr("Search"));
    results_group.set_title(&tr("Results"));
    results_group.set_description(Some(&tr(
        "Direct matches come first. Pick the game that matches this shortcut.",
    )));

    // The WrapBox is added as a plain child of the group in code: it reflows
    // its 160x240 cards when the sheet narrows, and each line is centred.
    let cards_box = adw::WrapBox::new();
    cards_box.set_align(0.5);
    cards_box.set_child_spacing(10);
    cards_box.set_line_spacing(10);
    cards_box.set_halign(gtk::Align::Fill);
    cards_box.set_visible(false);
    cards_box.set_margin_top(12);
    cards_box.set_margin_bottom(12);
    results_group.add(&cards_box);

    let generation = Rc::new(Cell::new(0u64));

    let run_search: Rc<dyn Fn()> = {
        let query_row = query_row.clone();
        let results_group = results_group.clone();
        let results_spinner = results_spinner.clone();
        let cards_box = cards_box.clone();
        let generation = generation.clone();
        let dialog = dialog.clone();
        let on_pick = on_pick.clone();
        Rc::new(move || {
            let query = query_row.text().trim().to_string();
            if query.is_empty() {
                return;
            }
            let token = generation.get() + 1;
            generation.set(token);
            // Enter is caught before the row sees it, so a row that was typed
            // in keeps the apply flag set; toggling it off and on hides the
            // magnifier again the way the apply path would.
            query_row.set_show_apply_button(false);
            query_row.set_show_apply_button(true);
            while let Some(child) = cards_box.first_child() {
                child.unparent();
            }
            cards_box.set_visible(false);
            results_spinner.set_visible(true);
            results_group.set_description(Some(&tr(
                "Direct matches come first. Pick the game that matches this shortcut.",
            )));
            let query_for_result = query.clone();
            let cards_box = cards_box.clone();
            let results_group = results_group.clone();
            let results_spinner = results_spinner.clone();
            let generation = generation.clone();
            let dialog = dialog.clone();
            let on_pick = on_pick.clone();
            ui_common::run_async(
                move || artwork::search_store(&query, 40),
                move |result| {
                    if generation.get() != token {
                        return;
                    }
                    results_spinner.set_visible(false);
                    while let Some(child) = cards_box.first_child() {
                        child.unparent();
                    }
                    match result {
                        Ok(items) if items.is_empty() => {
                            results_group
                                .set_description(Some(&tr("No results. Try a different name.")));
                        }
                        Ok(items) => {
                            results_group.set_description(Some(&tr(
                                "Direct matches come first. Pick the game that matches this shortcut.",
                            )));
                            // The game already matched is not a change option,
                            // so the picker only lists the other releases.
                            let ordered: Vec<_> =
                                artwork::prioritize_results(&query_for_result, items)
                                    .into_iter()
                                    .filter(|item| Some(item.id) != current_id)
                                    .collect();
                            let has_cards = !ordered.is_empty();
                            if !has_cards {
                                results_group.set_description(Some(&tr(
                                    "No results. Try a different name.",
                                )));
                            }
                            #[cfg(debug_assertions)]
                            let grid_started = std::time::Instant::now();
                            #[cfg(debug_assertions)]
                            let grid_count = ordered.len();
                            for item in ordered {
                                let label = item.card_label();
                                let card =
                                    crate::art_card::ArtCard::new(Some(&label), &tr("Choose"));
                                card.pin_caption();
                                card.set_portrait_size(160, 240);
                                card.show_spinner();
                                card.button().set_visible(true);
                                let dialog_for_click = dialog.clone();
                                let on_pick_for_click = on_pick.clone();
                                let item_for_click = item.clone();
                                card.connect_clicked(move || {
                                    dialog_for_click.close();
                                    (on_pick_for_click)(item_for_click.clone());
                                });
                                load_card_art(&card, item.id, &label, generation.clone(), token);
                                cards_box.append(&card.button());
                            }
                            cards_box.set_visible(has_cards);
                            #[cfg(debug_assertions)]
                            if std::env::var_os("NONSTEAM_TRACE_FLOW").is_some() {
                                eprintln!(
                                    "TRACE match picker built {grid_count} cards in {:?}",
                                    grid_started.elapsed()
                                );
                            }
                        }
                        Err(error) => {
                            results_group.set_description(Some(&glib::markup_escape_text(
                                &format!("{}: {error}", tr("Search failed")),
                            )));
                        }
                    }
                    ui_common::fit_dialog_to_content_later(&dialog);
                },
            );
        })
    };

    query_row.connect_apply({
        let run_search = run_search.clone();
        move |_| run_search()
    });
    crate::flow_keys::install_return_action(&query_row, run_search.clone());

    if initial_query.trim().is_empty() {
        results_spinner.set_visible(false);
    } else {
        query_row.set_text(initial_query);
        run_search();
    }
    glib::timeout_add_local_once(std::time::Duration::from_millis(250), {
        let query_row = query_row.clone();
        move || {
            query_row.grab_focus();
        }
    });

    crate::present_dialog("match-picker", &dialog, parent);
    ui_common::fit_dialog_to_content_later(&dialog);
    dialog
}

/// Load a card's Steam portrait, discarding an answer from an older search.
fn load_card_art(
    card: &crate::art_card::ArtCard,
    store_id: u64,
    name: &str,
    generation: Rc<Cell<u64>>,
    token: u64,
) {
    let url = artwork::steam_portrait_card_url(store_id);
    if url.is_empty() {
        card.show_placeholder(name);
        return;
    }
    let card = card.clone();
    let name = name.to_string();
    ui_common::load_texture_async(url, move |texture| {
        if generation.get() != token {
            return;
        }
        match texture {
            Some(texture) => card.show_texture(Some(&texture)),
            None => card.show_placeholder(&name),
        }
    });
}
