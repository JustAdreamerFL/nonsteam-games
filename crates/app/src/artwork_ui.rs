use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::artwork::{self, ASSET_SPECS, Artwork, AssetSpec};
use nonsteam_core::sgdb::{self, SgdbAsset, SgdbGame};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::i18n::tr;
use crate::ui_common;

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ArtworkOption {
    pub url: String,
    pub thumb: String,
    pub style: String,
    pub width: u32,
    pub height: u32,
    pub is_official: bool,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct ArtworkCatalog {
    pub art: Artwork,
    pub native: BTreeMap<String, String>,
    pub official: BTreeMap<String, ArtworkOption>,
    pub assets: BTreeMap<String, Vec<SgdbAsset>>,
    pub store_id: Option<u64>,
    pub sgdb_game: Option<SgdbGame>,
}

fn same_game_name(candidate: &str, requested: &str) -> bool {
    let key = |value: &str| -> String {
        value
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let left = key(candidate);
    let right = key(requested);
    !left.is_empty() && !right.is_empty() && (left.contains(&right) || right.contains(&left))
}

fn best_named_match(name: &str, matches: Vec<SgdbGame>) -> Option<SgdbGame> {
    let key = |value: &str| -> String {
        value
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let wanted = key(name);
    if wanted.is_empty() {
        return matches.into_iter().next();
    }
    if let Some(exact) = matches.iter().find(|game| key(&game.name) == wanted) {
        return Some(exact.clone());
    }
    matches
        .into_iter()
        .filter(|game| key(&game.name).contains(&wanted))
        .max_by_key(|game| key(&game.name).len())
        .or(None)
}

pub fn load_catalog(name: &str, requested_store: Option<u64>) -> Result<ArtworkCatalog, String> {
    let mut store_id = requested_store;
    if store_id.is_none() {
        store_id = artwork::find_steam_game(name).map(|item| item.id);
    }
    let Some(store_id) = store_id else {
        return Ok(ArtworkCatalog::default());
    };
    let art = artwork::steam_appdetails(store_id);
    let native = artwork::steam_library_art(store_id);
    let mut official = BTreeMap::new();
    for spec in ASSET_SPECS.iter() {
        let url = artwork::official_art_url(spec.key, &art, store_id, Some(&native));
        if url.is_empty() {
            continue;
        }
        official.insert(
            spec.key.to_string(),
            ArtworkOption {
                url: url.clone(),
                thumb: url,
                style: tr("Steam official"),
                width: spec.size.map(|(width, _)| width).unwrap_or(0),
                height: spec.size.map(|(_, height)| height).unwrap_or(0),
                is_official: true,
            },
        );
    }

    let mut assets: BTreeMap<String, Vec<SgdbAsset>> = BTreeMap::new();
    let mut sgdb_game = None;
    if sgdb::has_key() {
        let by_steam = sgdb::game_by_steam(store_id);
        let mut game = by_steam.filter(|game| same_game_name(&game.name, name));
        if game.is_none()
            && let Ok(matches) = sgdb::autocomplete(name)
        {
            game = best_named_match(name, matches);
        }
        if let Some(game) = game.clone() {
            for (key, kind) in [
                ("wide", "grids"),
                ("portrait", "grids"),
                ("hero", "heroes"),
                ("icon", "icons"),
                ("logo", "logos"),
            ] {
                let raw = sgdb::assets(kind, game.id).unwrap_or_default();
                let accepted: Vec<SgdbAsset> = raw
                    .into_iter()
                    .filter(|asset| {
                        if key == "logo" {
                            asset.width > 0 && asset.height > 0
                        } else if let Some(spec) = artwork::spec(key) {
                            let (width, height) = spec.size.unwrap_or((0, 0));
                            sgdb::ratio_ok(asset.width, asset.height, width, height)
                        } else {
                            false
                        }
                    })
                    .collect();
                assets.insert(key.to_string(), accepted);
            }
            sgdb_game = Some(game);
        }
    }

    Ok(ArtworkCatalog {
        art,
        native,
        official,
        assets,
        store_id: Some(store_id),
        sgdb_game,
    })
}

pub fn slot_specs() -> &'static [AssetSpec] {
    &ASSET_SPECS
}

/// Columns used by the artwork slot grids.
pub const SLOT_COLUMNS: i32 = 3;
const SLOT_SPACING: i32 = 10;

/// Final height of the slots grid before the artwork catalogue loads. Every
/// slot card has the same fixed layout, so the grid is just rows of uniform
/// cards plus spacing; knowing that avoids resizing the dialog later.
pub fn slots_grid_height(width: i32) -> i32 {
    let count = slot_specs().len() as i32;
    let rows = (count + SLOT_COLUMNS - 1) / SLOT_COLUMNS;
    let card_width = ((width - (SLOT_COLUMNS - 1) * SLOT_SPACING) / SLOT_COLUMNS).max(1);
    let probe = slot_card(
        &ArtworkCatalog::default(),
        &BTreeMap::new(),
        "portrait",
        || {},
    );
    let (_, card_height, _, _) = probe.measure(gtk::Orientation::Vertical, card_width);
    rows * card_height + (rows - 1) * SLOT_SPACING
}

fn picker_tile_size(key: &str) -> (i32, i32, i32, i32) {
    match key {
        "wide" | "hero" => (300, 220, 284, 150),
        "portrait" => (180, 300, 153, 225),
        _ => (220, 210, 204, 140),
    }
}

/// Height the picker flow needs for `count` tiles of one artwork type. Tile
/// sizes are fixed per type, so the row count follows from the width without
/// waiting for the FlowBox to be allocated.
pub fn picker_grid_height(key: &str, count: usize, width: i32) -> i32 {
    const SPACING: i32 = 12;
    const MARGIN: i32 = 18;
    let (tile_width, tile_height, _, _) = picker_tile_size(key);
    let available = (width - 2 * MARGIN).max(tile_width);
    let columns = ((available + SPACING) / (tile_width + SPACING)).clamp(2, 4);
    let rows = (count as i32 + columns - 1) / columns;
    rows * (tile_height + SPACING) + 2 * MARGIN
}

pub fn slot_label(key: &str) -> String {
    match key {
        "wide" => tr("Library card (wide)"),
        "portrait" => tr("Portrait capsule"),
        "hero" => tr("Hero banner"),
        "logo" => tr("Logo"),
        "icon" => tr("Shortcut icon"),
        _ => key.to_string(),
    }
}

pub fn selected_url(
    catalog: &ArtworkCatalog,
    choices: &BTreeMap<String, String>,
    key: &str,
) -> Option<String> {
    choices
        .get(key)
        .cloned()
        .or_else(|| catalog.official.get(key).map(|option| option.url.clone()))
}

pub fn slot_card<F>(
    catalog: &ArtworkCatalog,
    choices: &BTreeMap<String, String>,
    key: &str,
    on_click: F,
) -> gtk::Button
where
    F: Fn() + 'static,
{
    let spec = artwork::spec(key).expect("known artwork slot");
    let builder = crate::ui_builder("slot");
    let button: gtk::Button = builder.object("card").expect("artwork slot");
    let well: gtk::Box = builder.object("well").expect("slot well");
    let picture: gtk::Picture = builder.object("picture").expect("slot picture");
    let label: gtk::Label = builder.object("caption_label").expect("slot caption");

    well.set_size_request(174, 154);
    picture.set_size_request(174, 154);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    button.set_tooltip_text(Some(&tr("Change artwork")));
    label.set_label(&slot_label(spec.key));
    picture.set_content_fit(if matches!(key, "portrait" | "logo" | "icon") {
        gtk::ContentFit::Contain
    } else {
        gtk::ContentFit::Cover
    });

    if let Some(url) = selected_url(catalog, choices, key) {
        load_picture(&picture, &url);
    }

    button.connect_clicked(move |_| on_click());
    button
}

fn load_picture(picture: &gtk::Picture, url: &str) {
    if url.starts_with("http") {
        let picture = picture.clone();
        ui_common::load_texture_async(url.to_string(), move |texture| {
            ui_common::set_picture_from_texture(&picture, texture.as_ref());
        });
    } else {
        ui_common::set_picture_from_path(picture, Some(std::path::Path::new(url)));
    }
}

pub fn open_picker_dialog(
    parent: &adw::Dialog,
    container_height: i32,
    key: &str,
    catalog: &ArtworkCatalog,
    current: Option<&str>,
    on_pick: Rc<dyn Fn(String)>,
) {
    let spec = artwork::spec(key).expect("known artwork slot");
    let builder = crate::ui_builder("picker");
    let dialog: adw::Dialog = builder.object("picker_dialog").expect("picker dialog");
    let flow: gtk::FlowBox = builder.object("picker_flow").expect("picker flow");
    let scroller: gtk::ScrolledWindow = builder.object("picker_scroller").expect("picker scroller");
    let empty: adw::StatusPage = builder.object("picker_empty").expect("picker empty");

    dialog.set_title(&slot_label(spec.key));
    let items = picker_items(key, catalog);
    if items.is_empty() {
        empty.set_title(&tr("No variants available"));
        empty.set_visible(true);
        scroller.set_visible(false);
    } else {
        for (index, item) in items.iter().enumerate() {
            let button = picker_tile(item, current == Some(item.url.as_str()), key);
            let items_for_click = items.clone();
            let on_pick = on_pick.clone();
            let parent = parent.clone();
            let key = key.to_string();
            button.connect_clicked(move |_| {
                open_preview_dialog(
                    &parent,
                    &key,
                    items_for_click.clone(),
                    index,
                    on_pick.clone(),
                );
            });
            flow.append(&button);
        }
        #[cfg(debug_assertions)]
        if std::env::var_os("NONSTEAM_TEST_OPEN_PREVIEW").is_some() {
            let parent = parent.clone();
            let key = key.to_string();
            let items = items.clone();
            let on_pick = on_pick.clone();
            gtk::glib::timeout_add_seconds_local_once(1, move || {
                open_preview_dialog(&parent, &key, items, 0, on_pick);
            });
        }
    }
    // Tile sizes are fixed per artwork type, so the final flow height is
    // known now even though the FlowBox cannot be measured before allocation.
    let reserved = if items.is_empty() {
        0
    } else {
        picker_grid_height(key, items.len(), dialog.content_width())
    };
    ui_common::fit_dialog_to_content_reserving(&dialog, container_height, 700, 24, reserved);
    crate::track_dialog(&dialog);
    dialog.present(Some(parent));
}

#[derive(Clone)]
struct PreviewItem {
    url: String,
    thumb: String,
    title: String,
    dimensions: String,
}

fn picker_items(key: &str, catalog: &ArtworkCatalog) -> Vec<PreviewItem> {
    let mut items = Vec::<PreviewItem>::new();
    if let Some(official) = catalog.official.get(key) {
        items.push(PreviewItem {
            url: official.url.clone(),
            thumb: official.thumb.clone(),
            title: tr("Steam official"),
            dimensions: format!("{}×{}", official.width, official.height),
        });
    }
    for asset in catalog.assets.get(key).cloned().unwrap_or_default() {
        items.push(PreviewItem {
            url: asset.url.clone(),
            thumb: if asset.thumb.is_empty() {
                asset.url.clone()
            } else {
                asset.thumb.clone()
            },
            title: tr(&artwork::style_label(&asset.style)),
            dimensions: format!("{}×{}", asset.width, asset.height),
        });
    }
    items
}

fn open_preview_dialog(
    parent: &adw::Dialog,
    key: &str,
    items: Vec<PreviewItem>,
    start_index: usize,
    on_use: Rc<dyn Fn(String)>,
) {
    let builder = crate::ui_builder("preview");
    let dialog: adw::Dialog = builder.object("preview_dialog").expect("preview dialog");
    let previous: gtk::Button = builder.object("previous_button").expect("previous");
    let next: gtk::Button = builder.object("next_button").expect("next");
    let zoom_out: gtk::Button = builder.object("zoom_out_button").expect("zoom out");
    let zoom_in: gtk::Button = builder.object("zoom_in_button").expect("zoom in");
    let reset: gtk::Button = builder.object("reset_zoom_button").expect("reset zoom");
    let picture: gtk::Picture = builder.object("preview_picture").expect("preview picture");
    let dimensions: gtk::Label = builder.object("dimensions_label").expect("dimensions");
    let use_button: gtk::Button = builder.object("use_button").expect("use button");

    dialog.set_title(&slot_label(key));
    previous.set_tooltip_text(Some(&tr("Previous variant")));
    next.set_tooltip_text(Some(&tr("Next variant")));
    zoom_out.set_tooltip_text(Some(&tr("Zoom out")));
    zoom_in.set_tooltip_text(Some(&tr("Zoom in")));
    reset.set_tooltip_text(Some(&tr("Reset zoom")));
    use_button.set_label(&tr("Use this variant"));

    let base = Rc::new(Cell::new((960i32, 720i32)));
    let zoom = Rc::new(Cell::new(1.0f64));
    let apply_zoom = {
        let picture = picture.clone();
        let base = base.clone();
        let zoom = zoom.clone();
        Rc::new(move || {
            let (width, height) = base.get();
            let factor = zoom.get();
            picture.set_size_request(
                ((width as f64) * factor).max(64.0) as i32,
                ((height as f64) * factor).max(64.0) as i32,
            );
        })
    };

    let items = Rc::new(items);
    let current = Rc::new(Cell::new(0usize));
    let current_url = Rc::new(RefCell::new(String::new()));
    let generation = Rc::new(Cell::new(0u64));
    let show: Rc<dyn Fn(usize)> = {
        let items = items.clone();
        let picture = picture.clone();
        let base = base.clone();
        let zoom = zoom.clone();
        let apply_zoom = apply_zoom.clone();
        let current = current.clone();
        let current_url = current_url.clone();
        let generation = generation.clone();
        let dimensions = dimensions.clone();
        Rc::new(move |requested: usize| {
            let len = items.len();
            if len == 0 {
                return;
            }
            let index = requested % len;
            current.set(index);
            let item = &items[index];
            *current_url.borrow_mut() = item.url.clone();
            dimensions.set_text(&format!(
                "{} · {} · {} / {}",
                item.title,
                item.dimensions,
                index + 1,
                len
            ));
            let token = generation.get().wrapping_add(1);
            generation.set(token);
            zoom.set(1.0);
            let picture = picture.clone();
            let base = base.clone();
            let apply_zoom = apply_zoom.clone();
            let generation = generation.clone();
            ui_common::load_texture_async(item.url.clone(), move |texture| {
                if generation.get() != token {
                    return;
                }
                if let Some(texture) = texture {
                    base.set((texture.width(), texture.height()));
                    picture.set_paintable(Some(&texture));
                    apply_zoom();
                }
            });
        })
    };
    if items.is_empty() {
        use_button.set_sensitive(false);
    }
    previous.set_sensitive(items.len() > 1);
    next.set_sensitive(items.len() > 1);
    show(start_index.min(items.len().saturating_sub(1)));

    previous.connect_clicked({
        let show = show.clone();
        let current = current.clone();
        let len = items.len();
        move |_| {
            let index = if current.get() == 0 {
                len.saturating_sub(1)
            } else {
                current.get() - 1
            };
            show(index);
        }
    });
    next.connect_clicked({
        let show = show.clone();
        let current = current.clone();
        let len = items.len();
        move |_| show((current.get() + 1) % len.max(1))
    });

    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed({
        let show = show.clone();
        let current = current.clone();
        let len = items.len();
        move |_, key, _, _| match key {
            gtk::gdk::Key::Left => {
                let index = if current.get() == 0 {
                    len.saturating_sub(1)
                } else {
                    current.get() - 1
                };
                show(index);
                gtk::glib::Propagation::Stop
            }
            gtk::gdk::Key::Right => {
                show((current.get() + 1) % len.max(1));
                gtk::glib::Propagation::Stop
            }
            _ => gtk::glib::Propagation::Proceed,
        }
    });
    dialog.add_controller(keys);

    zoom_out.connect_clicked({
        let zoom = zoom.clone();
        let apply_zoom = apply_zoom.clone();
        move |_| {
            zoom.set((zoom.get() / 1.25).max(0.25));
            apply_zoom();
        }
    });
    zoom_in.connect_clicked({
        let zoom = zoom.clone();
        let apply_zoom = apply_zoom.clone();
        move |_| {
            zoom.set((zoom.get() * 1.25).min(4.0));
            apply_zoom();
        }
    });
    reset.connect_clicked({
        let zoom = zoom.clone();
        let apply_zoom = apply_zoom.clone();
        move |_| {
            zoom.set(1.0);
            apply_zoom();
        }
    });
    use_button.connect_clicked({
        let dialog = dialog.clone();
        let current_url = current_url.clone();
        move |_| {
            let url = current_url.borrow().clone();
            if !url.is_empty() {
                on_use(url);
                dialog.close();
            }
        }
    });
    crate::track_dialog(&dialog);
    dialog.present(Some(parent));
}

fn picker_tile(item: &PreviewItem, selected: bool, key: &str) -> gtk::Button {
    let builder = crate::ui_builder("picker-tile");
    let button: gtk::Button = builder.object("tile").expect("picker tile");
    let well: gtk::Box = builder.object("well").expect("picker well");
    let picture: gtk::Picture = builder.object("picture").expect("picker picture");
    let title: gtk::Label = builder.object("title_label").expect("picker title");
    let dims: gtk::Label = builder.object("dims_label").expect("picker dimensions");

    let (tile_width, tile_height, well_width, well_height) = picker_tile_size(key);
    button.set_size_request(tile_width, tile_height);
    well.set_size_request(well_width, well_height);
    picture.set_size_request(well_width, well_height);
    picture.set_hexpand(false);
    picture.set_vexpand(false);

    if selected {
        button.add_css_class("selected");
    }
    title.set_label(&item.title);
    dims.set_label(&item.dimensions);
    picture.set_content_fit(if matches!(key, "portrait" | "logo" | "icon") {
        gtk::ContentFit::Contain
    } else {
        gtk::ContentFit::Cover
    });
    if key == "logo" {
        picture.add_css_class("logo-art");
    }
    load_picture(&picture, &item.thumb);
    button
}
