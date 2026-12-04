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
        .or_else(|| None)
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
        if game.is_none() {
            if let Ok(matches) = sgdb::autocomplete(name) {
                game = best_named_match(name, matches);
            }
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

fn slot_dimensions(key: &str) -> (i32, i32) {
    match key {
        "wide" => (360, 168),
        "portrait" => (180, 270),
        "hero" => (360, 116),
        "logo" => (180, 90),
        "icon" => (96, 96),
        _ => (180, 120),
    }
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
    let (width, height) = slot_dimensions(key);
    let button = gtk::Button::new();
    button.add_css_class("flat");
    button.add_css_class("art-slot");
    button.set_tooltip_text(Some(&tr("Change artwork")));
    button.set_size_request(width, height + 28);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
    let picture = gtk::Picture::new();
    picture.set_content_fit(if key == "logo" || key == "icon" {
        gtk::ContentFit::Contain
    } else {
        gtk::ContentFit::Cover
    });
    picture.set_size_request(width - 16, height);
    picture.add_css_class("art-preview");
    if let Some(url) = selected_url(catalog, choices, key) {
        if url.starts_with("http") {
            let picture = picture.clone();
            ui_common::load_texture_async(url, move |texture| {
                ui_common::set_picture_from_texture(&picture, texture.as_ref());
            });
        } else {
            ui_common::set_picture_from_path(&picture, Some(std::path::Path::new(&url)));
        }
    }
    content.append(&picture);
    let label = gtk::Label::new(Some(&slot_label(spec.key)));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_xalign(0.0);
    label.add_css_class("caption");
    content.append(&label);
    button.set_child(Some(&content));
    button.connect_clicked(move |_| on_click());
    button
}

pub fn open_picker_dialog(
    parent: &adw::Dialog,
    key: &str,
    catalog: &ArtworkCatalog,
    current: Option<&str>,
    on_pick: Rc<dyn Fn(String)>,
) {
    let spec = artwork::spec(key).expect("known artwork slot");
    let dialog = adw::Dialog::builder()
        .title(slot_label(spec.key))
        .content_width(620)
        .content_height(700)
        .build();
    let content = build_picker_content(key, catalog, current, dialog.clone(), {
        let dialog = dialog.clone();
        let on_pick = on_pick.clone();
        Rc::new(move |url| {
            on_pick(url);
            dialog.close();
        })
    });
    dialog.set_child(Some(&content));
    dialog.present(Some(parent));
}

#[derive(Clone)]
struct PreviewItem {
    url: String,
    thumb: String,
    title: String,
    dimensions: String,
}

fn open_preview_dialog(
    parent: &adw::Dialog,
    key: &str,
    items: Vec<PreviewItem>,
    start_index: usize,
    on_use: Rc<dyn Fn(String)>,
) {
    let dialog = adw::Dialog::builder()
        .title(slot_label(key))
        .content_width(960)
        .content_height(720)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let previous = gtk::Button::from_icon_name("go-previous-symbolic");
    let next = gtk::Button::from_icon_name("go-next-symbolic");
    let zoom_out = gtk::Button::from_icon_name("zoom-out-symbolic");
    let zoom_in = gtk::Button::from_icon_name("zoom-in-symbolic");
    let reset = gtk::Button::with_label("1:1");
    previous.set_tooltip_text(Some(&tr("Previous variant")));
    next.set_tooltip_text(Some(&tr("Next variant")));
    zoom_out.set_tooltip_text(Some(&tr("Zoom out")));
    zoom_in.set_tooltip_text(Some(&tr("Zoom in")));
    reset.set_tooltip_text(Some(&tr("Reset zoom")));
    header.pack_start(&previous);
    header.pack_start(&next);
    header.pack_end(&reset);
    header.pack_end(&zoom_in);
    header.pack_end(&zoom_out);
    toolbar.add_top_bar(&header);

    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(false);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .child(&picture)
        .build();
    scroller.set_vexpand(true);
    toolbar.set_content(Some(&scroller));

    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bottom.set_halign(gtk::Align::End);
    bottom.set_margin_top(10);
    bottom.set_margin_bottom(10);
    bottom.set_margin_end(18);
    let dimensions = gtk::Label::new(None);
    dimensions.add_css_class("dim-label");
    dimensions.set_hexpand(true);
    dimensions.set_xalign(0.0);
    bottom.append(&dimensions);
    let use_button = gtk::Button::with_label(&tr("Use this variant"));
    use_button.add_css_class("suggested-action");
    bottom.append(&use_button);
    toolbar.add_bottom_bar(&bottom);
    dialog.set_child(Some(&toolbar));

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
    dialog.present(Some(parent));
}

fn build_picker_content(
    key: &str,
    catalog: &ArtworkCatalog,
    current: Option<&str>,
    parent: adw::Dialog,
    on_pick: Rc<dyn Fn(String)>,
) -> gtk::Widget {
    let key = key.to_string();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar.add_top_bar(&header);

    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .column_spacing(12)
        .row_spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .max_children_per_line(4)
        .min_children_per_line(2)
        .build();

    let mut items = Vec::<PreviewItem>::new();
    if let Some(official) = catalog.official.get(&key) {
        items.push(PreviewItem {
            url: official.url.clone(),
            thumb: official.thumb.clone(),
            title: tr("Steam official"),
            dimensions: format!("{}×{}", official.width, official.height),
        });
    }
    for asset in catalog.assets.get(&key).cloned().unwrap_or_default() {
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

    if items.is_empty() {
        let status = gtk::Label::new(Some(&tr("No variants available")));
        status.add_css_class("dim-label");
        status.set_margin_top(36);
        toolbar.set_content(Some(&status));
        return toolbar.upcast();
    }

    for (index, item) in items.iter().enumerate() {
        let button = picker_tile(
            &item.thumb,
            &item.title,
            &item.dimensions,
            current == Some(item.url.as_str()),
            &key,
        );
        let items_for_click = items.clone();
        let on_pick = on_pick.clone();
        let parent = parent.clone();
        let key = key.clone();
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

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&flow)
        .build();
    toolbar.set_content(Some(&scrolled));
    toolbar.upcast()
}

fn picker_tile(
    thumb: &str,
    title: &str,
    dimensions: &str,
    selected: bool,
    key: &str,
) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("flat");
    button.add_css_class("art-slot");
    if selected {
        button.add_css_class("selected");
    }
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let picture = gtk::Picture::new();
    picture.set_content_fit(if key == "logo" || key == "icon" {
        gtk::ContentFit::Contain
    } else {
        gtk::ContentFit::Cover
    });
    let (width, height) = slot_dimensions(key);
    picture.set_size_request(width - 24, height - 20);
    picture.add_css_class("art-preview");
    if key == "logo" {
        picture.add_css_class("logo-art");
    }
    if thumb.starts_with("http") {
        let picture = picture.clone();
        ui_common::load_texture_async(thumb.to_string(), move |texture| {
            ui_common::set_picture_from_texture(&picture, texture.as_ref());
        });
    } else {
        ui_common::set_picture_from_path(&picture, Some(std::path::Path::new(thumb)));
    }
    content.append(&picture);
    let label = gtk::Label::new(Some(title));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_xalign(0.0);
    label.add_css_class("caption");
    content.append(&label);
    let dims = gtk::Label::new(Some(dimensions));
    dims.add_css_class("dim-label");
    dims.add_css_class("caption");
    dims.set_xalign(0.0);
    content.append(&dims);
    button.set_child(Some(&content));
    button
}
