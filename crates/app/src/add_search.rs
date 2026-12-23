//! Full game search used when the automatic match is wrong.

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::artwork;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::i18n::tr;
use crate::ui_builder;
use crate::ui_common;

pub fn build_search_page(
    dialog: &adw::Dialog,
    initial_query: &str,
    on_query: Rc<dyn Fn(&str)>,
    on_pick: Rc<dyn Fn(artwork::SearchResult)>,
) -> adw::NavigationPage {
    let builder = ui_builder("add-search");
    let page: adw::NavigationPage = builder.object("search_page").expect("search page");
    let search_title: adw::WindowTitle = builder.object("search_title").expect("search title");
    let search_group: adw::PreferencesGroup = builder.object("search_group").expect("search group");
    let query_row: adw::EntryRow = builder.object("query_row").expect("query row");
    let results_group: adw::PreferencesGroup =
        builder.object("results_group").expect("results group");
    let results_spinner: adw::Spinner = builder.object("results_spinner").expect("results spinner");

    page.set_title(&tr("Search games"));
    search_title.set_title(&tr("Search games"));
    search_group.set_title(&tr("Search games"));
    search_group.set_description(Some(&tr(
        "Type a game name and press Enter to search for it.",
    )));
    query_row.set_title(&tr("Game name"));
    // GNOME HIG: a search field carries the magnifier, so the stock apply tick
    // of the entry row is retargeted instead of adding a second button.
    ui_common::retarget_apply_button(&query_row, "system-search-symbolic", &tr("Search"));
    results_group.set_title(&tr("Results"));
    results_group.set_description(Some(&tr("Pick the game that matches your executable.")));

    let rows: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    let generation = Rc::new(Cell::new(0u64));
    crate::flow_keys::install_vertical_arrow_keys(&results_group, rows.clone());

    let run_search: Rc<dyn Fn()> = {
        let query_row = query_row.clone();
        let results_group = results_group.clone();
        let rows = rows.clone();
        let generation = generation.clone();
        let on_pick = on_pick.clone();
        let dialog = dialog.clone();
        let results_spinner = results_spinner.clone();
        Rc::new(move || {
            let query = query_row.text().trim().to_string();
            if query.is_empty() {
                return;
            }
            let current = generation.get() + 1;
            generation.set(current);
            // The Return shortcut below runs the search in the capture
            // phase, before AdwEntryRow sees the key, so the row's own
            // activated path never clears its text-changed flag and the
            // apply (magnifier) button would stay up after Enter.
            // Toggling show-apply-button is the public way to reset that
            // flag: off clears it, and back on stays hidden until the next
            // edit. The button-click path already cleared it, so this is a
            // no-op there.
            query_row.set_show_apply_button(false);
            query_row.set_show_apply_button(true);
            for row in rows.borrow_mut().drain(..) {
                results_group.remove(&row);
            }
            // The spinner lives in the page body, not in the list: a spinner
            // row would show up a frame late and read as a result.
            results_spinner.set_visible(true);
            results_group.set_description(Some(&tr("Pick the game that matches your executable.")));
            // The results group is taller than the empty page, and the row list
            // changes again when Steam answers, so the sheet follows both.
            ui_common::fit_dialog_to_content_later(&dialog);
            let results_group = results_group.clone();
            let rows = rows.clone();
            let generation = generation.clone();
            let on_pick = on_pick.clone();
            let dialog = dialog.clone();
            let results_spinner = results_spinner.clone();
            let query_row_for_result = query_row.clone();
            ui_common::run_async(
                move || artwork::search_games(&query, 40),
                move |result| {
                    if generation.get() != current {
                        return;
                    }
                    for row in rows.borrow_mut().drain(..) {
                        results_group.remove(&row);
                    }
                    results_spinner.set_visible(false);
                    match result {
                        Ok(items) if items.is_empty() => {
                            results_group
                                .set_description(Some(&tr("No results. Try a different name.")));
                        }
                        Ok(items) => {
                            results_group.set_description(Some(&tr(
                                "Pick the game that matches your executable.",
                            )));
                            let first_item = items.first().cloned();
                            for item in &items {
                                let row = result_row(item, on_pick.clone());
                                results_group.add(&row);
                                rows.borrow_mut().push(row);
                            }
                            #[cfg(debug_assertions)]
                            if std::env::var_os("NONSTEAM_TEST_PICK_FIRST").is_some()
                                && let Some(first_item) = first_item
                            {
                                crate::flow_keys::trace("pick first scheduled");
                                let on_pick = on_pick.clone();
                                glib::timeout_add_local_once(
                                    std::time::Duration::from_millis(500),
                                    move || {
                                        crate::flow_keys::trace("pick first firing");
                                        on_pick(first_item.clone());
                                    },
                                );
                            }
                            // Enter in the search field has done its job; hand
                            // focus to the first result so arrows and Enter
                            // move on to the matching game, unless the user
                            // already moved focus somewhere else.
                            if crate::flow_keys::focus_is_within(&query_row_for_result)
                                && let Some(first) = rows.borrow().first().cloned()
                            {
                                crate::flow_keys::focus_when_ready(first.upcast(), "search result");
                            }
                        }
                        Err(error) => {
                            // The group description is markup (adw-preferences-group.ui
                            // sets use-markup), so escape the error text.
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
    // The search field edits the same name the shortcut is saved with: what
    // the user types here is what the next page and the library entry get,
    // not a copy that is thrown away when a result is picked.
    query_row.connect_changed(move |row| on_query(&row.text()));
    // The apply signal does not fire on Enter in this libadwaita build (the
    // same bug the name row had), so Return is caught on the row itself.
    crate::flow_keys::install_return_action(&query_row, {
        let run_search = run_search.clone();
        Rc::new(move || run_search())
    });

    if initial_query.trim().is_empty() {
        // Nothing to search yet, so the page must not sit there spinning.
        results_spinner.set_visible(false);
    } else {
        // The spinner is already on screen with the page, so the request can
        // start right away instead of after a settling timer.
        query_row.set_text(initial_query);
        run_search();
    }
    gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(250), {
        let query_row = query_row.clone();
        move || {
            query_row.grab_focus();
        }
    });

    page
}

fn result_row(
    item: &artwork::SearchResult,
    on_pick: Rc<dyn Fn(artwork::SearchResult)>,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(&item.name)
        .activatable(true)
        .build();
    row.set_title_lines(2);
    if !item.released.is_empty() {
        // The release date is what tells same-named releases such as the two
        // DOOM games apart in the store results.
        row.set_subtitle(&item.released);
    }
    if !item.tiny_image.is_empty() {
        let image = gtk::Image::new();
        image.set_pixel_size(40);
        image.set_size_request(40, 40);
        row.add_prefix(&image);
        ui_common::load_texture_async(item.tiny_image.clone(), move |texture| {
            if let Some(texture) = texture {
                image.set_paintable(Some(&texture));
            }
        });
    }
    let item_for_activate = item.clone();
    let on_pick_for_row = on_pick.clone();
    row.connect_activated(move |_| on_pick_for_row(item_for_activate.clone()));
    let item_for_return = item.clone();
    let on_pick_for_return = on_pick.clone();
    crate::flow_keys::install_return_action(
        &row,
        Rc::new(move || on_pick_for_return(item_for_return.clone())),
    );
    row
}
