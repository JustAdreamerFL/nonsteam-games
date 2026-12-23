use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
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

/// Identity of the artwork that is currently applied to a slot. The hash is
/// the primary check so a SteamGridDB reorder cannot move it, while the raw
/// URLs keep older saves (and artwork replaced by a sharper download) marked
/// by exact match.
#[derive(Clone, Default)]
pub struct PickerCurrent {
    tags: Vec<u64>,
    urls: Vec<String>,
}

impl PickerCurrent {
    pub fn from_url(url: &str) -> Self {
        let mut current = Self::default();
        current.add_url(url);
        current
    }

    pub fn add_tag(&mut self, tag: u64) {
        if !self.tags.contains(&tag) {
            self.tags.push(tag);
        }
    }

    pub fn add_url(&mut self, url: &str) {
        let url = url.trim();
        if url.is_empty() {
            return;
        }
        self.add_tag(artwork::artwork_tag(url));
        if !self.urls.iter().any(|known| known == url) {
            self.urls.push(url.to_string());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.urls.is_empty()
    }

    pub fn matches(&self, item: &PreviewItem) -> bool {
        self.tags.contains(&item.tag) || self.urls.iter().any(|url| url == &item.url)
    }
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

/// An explicit match picked in the Add wizard: a Steam store result or a
/// SteamGridDB game, told apart by `source`.
#[derive(Clone, Copy, Debug)]
pub struct MatchPick {
    pub id: u64,
    pub source: artwork::MatchSource,
}

/// What an explicit match means for the two artwork sources.
#[derive(Clone, Copy, Debug)]
enum MatchLookup {
    /// No explicit pick: the name decides, the stored Steam id is a fallback.
    Auto { stored: Option<u64> },
    /// A Steam store appid picked by the user.
    Explicit { id: Option<u64> },
    /// A SteamGridDB game picked by the user: there may be no Steam appid.
    Sgdb(u64),
}

pub fn load_catalog(
    name: &str,
    requested_store: Option<u64>,
    explicit_store: bool,
) -> Result<ArtworkCatalog, String> {
    let lookup = if explicit_store {
        MatchLookup::Explicit {
            id: requested_store,
        }
    } else {
        MatchLookup::Auto {
            stored: requested_store,
        }
    };
    load_catalog_with(name, lookup)
}

/// Catalog for a match picked in the Add wizard. A SteamGridDB pick resolves
/// that game directly, without needing a Steam appid for it, so a game that
/// is not on Steam still gets its artwork.
pub fn load_catalog_for_pick(name: &str, pick: MatchPick) -> Result<ArtworkCatalog, String> {
    load_catalog_with(
        name,
        match pick.source {
            artwork::MatchSource::Steam => MatchLookup::Explicit { id: Some(pick.id) },
            artwork::MatchSource::Sgdb => MatchLookup::Sgdb(pick.id),
        },
    )
}

fn load_catalog_with(name: &str, lookup: MatchLookup) -> Result<ArtworkCatalog, String> {
    // An explicit match (the Add Game match card or the Edit match picker)
    // decides for both artwork sources. Without one, the shortcut name decides
    // first and the stored Steam match is only a fallback for names that do
    // not identify a game.
    let name_store = match lookup {
        MatchLookup::Auto { .. } => artwork::find_steam_game(name).map(|item| item.id),
        _ => None,
    };
    let store_id = match lookup {
        MatchLookup::Auto { stored } => name_store.or(stored),
        MatchLookup::Explicit { id } => id,
        MatchLookup::Sgdb(_) => None,
    };
    // Independent network lookups run together: Steam details, Steam CDN
    // artwork and the SteamGridDB game lookup otherwise each wait for the
    // previous one, which is what made the catalog take many seconds when a
    // request was slow.
    let has_sgdb = sgdb::has_key();
    let (art, native, sgdb_game) = std::thread::scope(|scope| {
        let art_handle =
            scope.spawn(move || store_id.map(artwork::steam_appdetails).unwrap_or_default());
        let native_handle =
            scope.spawn(move || store_id.map(artwork::steam_library_art).unwrap_or_default());
        let sgdb_handle = scope.spawn(move || {
            if has_sgdb {
                match lookup {
                    MatchLookup::Sgdb(id) => sgdb::game_by_id(id),
                    MatchLookup::Explicit { id } => sgdb::game_for_explicit(name, id),
                    MatchLookup::Auto { .. } => sgdb::game_for(name, store_id),
                }
            } else {
                None
            }
        });
        (
            art_handle.join().unwrap_or_default(),
            native_handle.join().unwrap_or_default(),
            sgdb_handle.join().unwrap_or_default(),
        )
    });
    let mut official = BTreeMap::new();
    if let Some(store_id) = store_id {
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
    }

    let mut assets: BTreeMap<String, Vec<SgdbAsset>> = BTreeMap::new();
    if let Some(game) = sgdb_game.as_ref() {
        let kinds = [
            ("wide", "grids"),
            ("portrait", "grids"),
            ("hero", "heroes"),
            ("icon", "icons"),
            ("logo", "logos"),
        ];
        let accepted_per_kind: Vec<(String, Vec<SgdbAsset>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = kinds
                .iter()
                .map(|(key, kind)| {
                    let key = key.to_string();
                    let kind = kind.to_string();
                    let game_id = game.id;
                    scope.spawn(move || {
                        let raw = sgdb::assets(&kind, game_id).unwrap_or_default();
                        let accepted: Vec<SgdbAsset> = raw
                            .into_iter()
                            .filter(|asset| {
                                if key == "logo" {
                                    asset.width > 0 && asset.height > 0
                                } else if let Some(spec) = artwork::spec(&key) {
                                    let (width, height) = spec.size.unwrap_or((0, 0));
                                    sgdb::ratio_ok(asset.width, asset.height, width, height)
                                } else {
                                    false
                                }
                            })
                            .collect();
                        (key, accepted)
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect()
        });
        for (key, accepted) in accepted_per_kind {
            assets.insert(key, accepted);
        }
    }

    Ok(ArtworkCatalog {
        art,
        native,
        official,
        assets,
        store_id,
        sgdb_game,
    })
}

/// Visual order in the artwork dialog: the two landscape types first, then
/// the square and portrait ones side by side.
pub fn slot_specs() -> [&'static AssetSpec; 5] {
    ["wide", "hero", "icon", "portrait", "logo"]
        .map(|key| artwork::spec(key).expect("known artwork slot"))
}

fn experimental_layout() -> bool {
    std::env::var("NONSTEAM_ARTWORK_LAYOUT").is_ok_and(|value| value.trim() == "experiment")
}

fn picker_tile_size(key: &str) -> (i32, i32, i32, i32) {
    // Tile and artwork well both follow the real aspect ratio of the layer:
    // wide 920x430, hero 1920x620, portrait 600x900, logo 224x134, icon 1:1.
    let (tile_width, well_width, well_height) = match key {
        "wide" => (300, 284, 132),
        "hero" => (300, 284, 92),
        "icon" => (156, 140, 140),
        "portrait" => (170, 154, 230),
        "logo" => (240, 224, 134),
        _ => (220, 204, 140),
    };
    (tile_width, well_height + 16, well_width, well_height)
}

pub fn slot_label(key: &str) -> String {
    match key {
        "wide" => tr("Library card"),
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

/// Fill a choice for every slot that would otherwise be empty: when there is
/// no Steam official artwork, the first SteamGridDB asset is the default the
/// slot previews and the install uses. Without it a game that has no Steam
/// page shows empty slots even though SGDB has artwork, and the user has to
/// open every picker by hand.
pub fn seed_default_choices(catalog: &ArtworkCatalog, choices: &mut BTreeMap<String, String>) {
    for spec in slot_specs() {
        if choices.contains_key(spec.key) || catalog.official.contains_key(spec.key) {
            continue;
        }
        if let Some(asset) = catalog.assets.get(spec.key).and_then(|items| items.first()) {
            choices.insert(spec.key.to_string(), asset.url.clone());
        }
    }
}

/// Image well of a slot card: a fixed-size stacking surface for the picture
/// plus its spinner and empty-state label. A plain overlay measures at its
/// picture's natural size, which is the loaded texture's pixel size, so a
/// portrait capsule texture made every card in its row hundreds of pixels
/// tall on a window with room to spare (the size request only sets the
/// minimum, and the squeezed look on smaller windows hid that). This widget
/// measures at the well size instead and allocates the picture to fill it
/// and the overlay children centered at their natural size. GtkOverlay
/// itself cannot be subclassed in gtk4-rs (it has no Impl trait), hence the
/// direct Widget parent with manual allocation.
#[derive(Default)]
pub struct SlotWellImp {
    picture: RefCell<Option<gtk::Widget>>,
    overlays: RefCell<Vec<gtk::Widget>>,
}

const SLOT_WELL_HEIGHT: i32 = 154;

#[glib::object_subclass]
impl ObjectSubclass for SlotWellImp {
    const NAME: &'static str = "NsgSlotWell";
    type Type = SlotWell;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for SlotWellImp {
    fn dispose(&self) {
        if let Some(picture) = self.picture.borrow_mut().take() {
            picture.unparent();
        }
        for child in self.overlays.borrow_mut().drain(..) {
            child.unparent();
        }
    }
}

impl WidgetImpl for SlotWellImp {
    fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
        let (request_width, request_height) = self.obj().size_request();
        match orientation {
            // The slot grid gives every card its exact allocation from the
            // artwork type's aspect ratio, so the well's minimum is zero and
            // its natural height is only a fallback for a standalone probe.
            gtk::Orientation::Horizontal => (0, request_width.max(0), 0, 0),
            gtk::Orientation::Vertical => {
                let natural = if request_height > 0 {
                    request_height
                } else {
                    SLOT_WELL_HEIGHT
                };
                (0, natural, 0, 0)
            }
            _ => (0, 0, 0, 0),
        }
    }

    fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
        self.parent_size_allocate(width, height, baseline);
        if let Some(picture) = self.picture.borrow().as_ref() {
            picture.size_allocate(&gtk::Allocation::new(0, 0, width.max(0), height.max(0)), -1);
        }
        for child in self.overlays.borrow().iter() {
            let natural_width = child.measure(gtk::Orientation::Horizontal, -1).1;
            let natural_height = child.measure(gtk::Orientation::Vertical, -1).1;
            let x = ((width - natural_width) / 2).max(0);
            let y = ((height - natural_height) / 2).max(0);
            child.size_allocate(
                &gtk::Allocation::new(x, y, natural_width.max(0), natural_height.max(0)),
                -1,
            );
        }
    }
}

glib::wrapper! {
    pub struct SlotWell(ObjectSubclass<SlotWellImp>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for SlotWell {
    fn default() -> Self {
        Self::new()
    }
}

impl SlotWell {
    pub fn new() -> Self {
        glib::Object::new()
    }

    pub fn set_child(&self, child: &impl glib::object::IsA<gtk::Widget>) {
        let child = child.clone().upcast::<gtk::Widget>();
        if let Some(previous) = self.imp().picture.borrow_mut().replace(child.clone()) {
            previous.unparent();
        }
        child.set_parent(self);
    }

    pub fn add_overlay(&self, child: &impl glib::object::IsA<gtk::Widget>) {
        let child = child.clone().upcast::<gtk::Widget>();
        self.imp().overlays.borrow_mut().push(child.clone());
        child.set_parent(self);
    }
}

const SLOT_GRID_DESIGN_WIDTH: i32 = 600;
const SLOT_GRID_MIN_WIDTH: i32 = 300;
const SLOT_CARD_CHROME_HEIGHT: i32 = 16;
const SLOT_GRID_GAP: i32 = 10;

/// Layout rectangles for the five slot cards in visual order: Library card
/// (wide) and Hero banner full-width and stacked first, then Shortcut icon,
/// Portrait capsule and Logo side by side. Every type keeps its own aspect
/// ratio and therefore its own height; widths only shrink when the sheet is
/// narrower than the 600 px design, never grow past it, so extra horizontal
/// space no longer stretches the cards taller.
fn slot_card_height_for(card_w: i32, ratio_w: f64, ratio_h: f64) -> i32 {
    let well_w = (card_w - 16).max(1);
    ((f64::from(well_w) * ratio_h / ratio_w).round() as i32).max(1) + SLOT_CARD_CHROME_HEIGHT
}

/// Experimental layout, enabled only with NONSTEAM_ARTWORK_LAYOUT=experiment:
/// a large portrait column on the left (portrait capsule with the shortcut
/// icon under it) next to a right column carrying library card, hero banner
/// and logo. All five slots fit on a standard screen without scrolling.
fn experiment_slot_rects(
    available: i32,
    used: i32,
    x0: i32,
    count: usize,
) -> Vec<(i32, i32, i32, i32)> {
    if count != 5 {
        return Vec::new();
    }
    let scale = f64::from(used) / f64::from(SLOT_GRID_DESIGN_WIDTH);
    let gap = ((12.0 * scale).round() as i32).max(1);
    let left_w = ((240.0 * scale).floor() as i32).max(40);
    let right_w = (used - gap - left_w).max(1);
    let right_x = x0 + left_w + gap;
    let portrait_h = slot_card_height_for(left_w, 600.0, 900.0);
    let icon_w = (((f64::from(left_w) * 0.56).round() as i32).max(48)).min(left_w);
    let icon_h = slot_card_height_for(icon_w, 1.0, 1.0);
    let wide_h = slot_card_height_for(right_w, 920.0, 430.0);
    let hero_h = slot_card_height_for(right_w, 1920.0, 620.0);
    let logo_h = slot_card_height_for(right_w, 224.0, 134.0);
    let mut rects = vec![(0, 0, 0, 0); 5];
    let right_y = 0;
    rects[0] = (right_x, right_y, right_w, wide_h);
    rects[1] = (right_x, right_y + wide_h + gap, right_w, hero_h);
    rects[2] = (x0, portrait_h + gap, icon_w, icon_h);
    rects[3] = (x0, 0, left_w, portrait_h);
    rects[4] = (
        right_x,
        right_y + wide_h + gap + hero_h + gap,
        right_w,
        logo_h,
    );
    let _ = available;
    rects
}

fn slot_rects(width: i32, count: usize) -> Vec<(i32, i32, i32, i32)> {
    let available = width.max(1);
    if experimental_layout() {
        // Slightly narrower than the default grid so the whole compact
        // arrangement fits a standard 750 px sheet without a scrollbar.
        let used = available.min(540);
        let x0 = (available - used) / 2;
        let rects = experiment_slot_rects(available, used, x0, count);
        if !rects.is_empty() {
            return rects;
        }
    }
    let used = available.min(SLOT_GRID_DESIGN_WIDTH);
    let x0 = (available - used) / 2;
    let scale = used as f64 / f64::from(SLOT_GRID_DESIGN_WIDTH);
    let full_well_w = (used - 16).max(1);
    let wide_h =
        ((f64::from(full_well_w) * 430.0 / 920.0).round() as i32).max(1) + SLOT_CARD_CHROME_HEIGHT;
    let hero_h =
        ((f64::from(full_well_w) * 620.0 / 1920.0).round() as i32).max(1) + SLOT_CARD_CHROME_HEIGHT;
    let mut rects = Vec::with_capacity(count.min(5));
    let mut y = 0;
    if count > 0 {
        rects.push((x0, y, used, wide_h));
        y += wide_h;
        if count > 1 {
            y += SLOT_GRID_GAP;
        }
    }
    if count > 1 {
        rects.push((x0, y, used, hero_h));
        y += hero_h;
        if count > 2 {
            y += SLOT_GRID_GAP;
        }
    }
    if count > 2 {
        let gap = ((SLOT_GRID_GAP as f64) * scale).floor().max(1.0) as i32;
        // Shortcut icon 1:1, Portrait capsule 2:3, Logo 5:3.
        let base_widths = [150.0, 190.0, 240.0];
        let widths: Vec<i32> = base_widths
            .iter()
            .map(|base| ((base * scale).floor() as i32).max(24))
            .collect();
        let total_w = widths.iter().sum::<i32>() + gap * 2;
        let mut x = x0 + ((used - total_w) / 2).max(0);
        for (index, card_w) in widths.iter().enumerate() {
            if index + 2 >= count {
                break;
            }
            let well_w = (card_w - 16).max(1);
            let well_h = match index {
                0 => well_w,
                1 => ((f64::from(well_w) * 900.0 / 600.0).round() as i32).max(1),
                _ => ((f64::from(well_w) * 134.0 / 224.0).round() as i32).max(1),
            };
            let card_h = well_h + SLOT_CARD_CHROME_HEIGHT;
            rects.push((x, y, *card_w, card_h));
            x += card_w + gap;
        }
    }
    rects
}

fn slot_grid_height(width: i32, count: usize) -> i32 {
    let rects = slot_rects(width, count);
    rects.iter().map(|(_, y, _, h)| *y + *h).max().unwrap_or(0)
}

/// The artwork dialog's slot layout: a custom measuring widget rather than
/// a homogeneous WrapBox so each artwork type gets its real shape.
#[derive(Default)]
pub struct SlotGridImp {
    cards: RefCell<Vec<gtk::Widget>>,
}

#[glib::object_subclass]
impl ObjectSubclass for SlotGridImp {
    const NAME: &'static str = "NsgSlotGrid";
    type Type = SlotGrid;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for SlotGridImp {
    fn dispose(&self) {
        for card in self.cards.borrow_mut().drain(..) {
            card.unparent();
        }
    }
}

impl WidgetImpl for SlotGridImp {
    fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
        let count = self.cards.borrow().len();
        match orientation {
            gtk::Orientation::Horizontal => (SLOT_GRID_MIN_WIDTH, SLOT_GRID_DESIGN_WIDTH, 0, 0),
            gtk::Orientation::Vertical => {
                let width = if for_size > 0 {
                    for_size
                } else {
                    SLOT_GRID_DESIGN_WIDTH
                };
                let height = slot_grid_height(width, count);
                (height, height, 0, 0)
            }
            _ => (0, 0, 0, 0),
        }
    }

    fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
        self.parent_size_allocate(width, height, baseline);
        let cards: Vec<gtk::Widget> = self.cards.borrow().clone();
        let rects = slot_rects(width, cards.len());
        for (card, (x, y, card_w, card_h)) in cards.iter().zip(rects.iter()) {
            card.size_allocate(
                &gtk::Allocation::new(*x, *y, (*card_w).max(0), (*card_h).max(0)),
                -1,
            );
        }
    }
}

glib::wrapper! {
    pub struct SlotGrid(ObjectSubclass<SlotGridImp>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for SlotGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl SlotGrid {
    pub fn new() -> Self {
        glib::Object::new()
    }

    pub fn add_card(&self, card: &impl IsA<gtk::Widget>) {
        let card: gtk::Widget = card.clone().upcast();
        card.set_parent(self);
        self.imp().cards.borrow_mut().push(card);
        self.queue_resize();
    }
}

/// A slot card that stays put. The catalog arriving or a variant being picked
/// loads the new picture into this existing card instead of rebuilding the
/// grid: a rebuild removes the widget the user may be focused on, which drops
/// keyboard focus out of the bottom sheet (and with it the sheet's Escape
/// shortcut).
#[derive(Clone)]
pub struct SlotCard {
    button: gtk::Button,
    key: String,
    picture: gtk::Picture,
    spinner_slot: adw::Spinner,
    empty_label: gtk::Label,
    load_generation: Rc<Cell<u64>>,
    /// The URL the well is showing (or fetching). Picking the variant that is
    /// already displayed skips the reload and the spinner completely.
    shown_url: Rc<RefCell<Option<String>>>,
}

impl SlotCard {
    pub fn button(&self) -> gtk::Button {
        self.button.clone()
    }

    /// Show this slot's artwork from the catalog and the current choices, the
    /// "No artwork" label when the slot has none, or the loading spinner while
    /// the catalog is still missing.
    pub fn show(&self, catalog: Option<&ArtworkCatalog>, choices: &BTreeMap<String, String>) {
        // Bump the generation so a slower earlier fetch cannot overwrite
        // this newer state when it finishes last.
        let generation = self.load_generation.get() + 1;
        self.load_generation.set(generation);
        match catalog {
            Some(catalog) => match selected_url(catalog, choices, &self.key) {
                Some(url) => self.show_url(&url),
                None => {
                    // Nothing to show and nothing loading: say so instead of
                    // leaving a bare grey well that reads as "still loading".
                    self.shown_url.replace(None);
                    self.spinner_slot.set_visible(false);
                    self.picture.set_visible(false);
                    self.empty_label.set_visible(true);
                }
            },
            None => {
                self.shown_url.replace(None);
                self.picture.set_visible(false);
                self.empty_label.set_visible(false);
                self.spinner_slot.set_visible(true);
            }
        }
    }

    /// Show one specific artwork URL in this slot's well, regardless of the
    /// confirmed choice. Used for the live preview while browsing variants
    /// in the preview viewer: the background card follows along immediately,
    /// and showing the confirmed artwork again (through `show`) is what a
    /// cancelled preview restores it to.
    pub fn show_url(&self, url: &str) {
        self.empty_label.set_visible(false);
        self.picture.set_visible(true);
        if let Some(texture) = ui_common::cached_texture(url) {
            // Already decoded (often by the preview or the live preview of
            // this very variant): swap it in with no spinner and no fetch.
            let generation = self.load_generation.get() + 1;
            self.load_generation.set(generation);
            self.shown_url.replace(Some(url.to_string()));
            self.picture.set_paintable(Some(&texture));
            self.spinner_slot.set_visible(false);
            return;
        }
        if self.shown_url.borrow().as_deref() == Some(url) && self.picture.paintable().is_some() {
            // The live preview is already loading this exact URL; keep the
            // placeholder picture, leave its generation untouched, and let
            // that fetch callback land.
            self.spinner_slot.set_visible(false);
            return;
        }
        let generation = self.load_generation.get() + 1;
        self.load_generation.set(generation);
        self.shown_url.replace(Some(url.to_string()));
        load_picture(
            &self.picture,
            Some(&self.spinner_slot),
            Some(&self.empty_label),
            url,
            Some((self.load_generation.clone(), generation)),
        );
    }

    /// Live-preview a variant whose thumbnail the picker has already
    /// loaded: show that cached thumbnail instantly (no spinner over a
    /// blank well), then swap in the full-size texture when it arrives.
    /// If the full texture is already cached it lands synchronously.
    pub fn show_preview(&self, thumb_url: &str, full_url: &str) {
        let generation = self.load_generation.get() + 1;
        self.load_generation.set(generation);
        self.empty_label.set_visible(false);
        self.picture.set_visible(true);
        self.shown_url.replace(Some(full_url.to_string()));
        if let Some(texture) = ui_common::cached_texture(full_url) {
            self.picture.set_paintable(Some(&texture));
            self.spinner_slot.set_visible(false);
            return;
        }
        let mut placeholder = false;
        if let Some(texture) = ui_common::cached_texture(thumb_url) {
            self.picture.set_paintable(Some(&texture));
            placeholder = true;
        }
        self.spinner_slot.set_visible(!placeholder);
        let counter = self.load_generation.clone();
        let picture = self.picture.clone();
        let spinner = self.spinner_slot.clone();
        let empty_label = self.empty_label.clone();
        ui_common::load_texture_async(full_url.to_string(), move |texture| {
            if counter.get() != generation {
                return;
            }
            spinner.set_visible(false);
            match texture {
                Some(texture) => picture.set_paintable(Some(&texture)),
                None if !placeholder => {
                    picture.set_visible(false);
                    empty_label.set_visible(true);
                }
                None => {}
            }
        });
    }
}

pub fn slot_card<F>(key: &str, on_click: F) -> SlotCard
where
    F: Fn() + 'static,
{
    let spec = artwork::spec(key).expect("known artwork slot");
    // Built in code rather than from the old slot template: the well has to
    // be the fixed-measure SlotWell above, which a template cannot name.
    let button = gtk::Button::new();
    button.add_css_class("card");
    button.add_css_class("slot-card");
    button.set_halign(gtk::Align::Fill);
    button.set_valign(gtk::Align::Fill);
    let label_text = slot_label(spec.key);
    // The slot grid allocates this card at the size of its artwork type;
    // the tooltip keeps the full layer name visible if the caption is cut.
    button.set_tooltip_text(Some(&label_text));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.set_margin_top(8);
    content.set_margin_bottom(8);
    content.set_margin_start(8);
    content.set_margin_end(8);
    content.set_valign(gtk::Align::Fill);

    let well = SlotWell::new();
    well.set_hexpand(true);
    well.set_vexpand(true);
    well.set_valign(gtk::Align::Fill);
    well.set_overflow(gtk::Overflow::Hidden);
    well.add_css_class("rounded-art");

    let picture = gtk::Picture::new();
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    picture.set_can_shrink(true);
    picture.set_content_fit(if matches!(key, "portrait" | "logo" | "icon") {
        gtk::ContentFit::Contain
    } else {
        gtk::ContentFit::Cover
    });
    well.set_child(&picture);

    let spinner_slot = adw::Spinner::new();
    spinner_slot.set_size_request(24, 24);
    spinner_slot.set_halign(gtk::Align::Center);
    spinner_slot.set_valign(gtk::Align::Center);
    spinner_slot.set_visible(false);
    well.add_overlay(&spinner_slot);

    let empty_label = gtk::Label::new(Some(&tr("No artwork")));
    empty_label.set_halign(gtk::Align::Center);
    empty_label.set_valign(gtk::Align::Center);
    empty_label.add_css_class("dim-label");
    empty_label.add_css_class("caption");
    empty_label.set_visible(false);
    well.add_overlay(&empty_label);

    // Same hover veil and hint pill as the library's artwork card, with a
    // pill that says what clicking a slot does here instead of editing.
    let hover_layer = gtk::Overlay::new();
    hover_layer.set_halign(gtk::Align::Fill);
    hover_layer.set_valign(gtk::Align::Fill);
    hover_layer.set_can_target(false);
    hover_layer.set_opacity(0.0);
    let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scrim.set_halign(gtk::Align::Fill);
    scrim.set_valign(gtk::Align::Fill);
    scrim.set_hexpand(true);
    scrim.set_vexpand(true);
    scrim.set_can_target(false);
    scrim.add_css_class("card-scrim");
    hover_layer.set_child(Some(&scrim));
    let hint = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    hint.set_halign(gtk::Align::Center);
    hint.set_valign(gtk::Align::Center);
    hint.set_can_target(false);
    hint.add_css_class("card-hint");
    let hint_icon = gtk::Image::from_icon_name("view-grid-symbolic");
    hint.append(&hint_icon);
    let hint_label = gtk::Label::new(Some(&tr("Show variants")));
    hint.append(&hint_label);
    hover_layer.add_overlay(&hint);

    let art = gtk::Overlay::new();
    art.set_hexpand(true);
    art.set_vexpand(true);
    art.set_overflow(gtk::Overflow::Hidden);
    art.add_css_class("rounded-art");
    art.set_child(Some(&well));
    art.add_overlay(&hover_layer);

    // The slot name lives in the card's black bottom bar over the picture,
    // the same treatment as the library artwork cards and the individual
    // variant tiles, instead of a separate line under the image.
    let caption_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    caption_bar.set_halign(gtk::Align::Fill);
    caption_bar.set_valign(gtk::Align::End);
    caption_bar.set_can_target(false);
    caption_bar.add_css_class("media-caption");
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_single_line_mode(true);
    label.set_max_width_chars(1);
    label.add_css_class("caption");
    label.set_label(&label_text);
    label.set_tooltip_text(Some(&label_text));
    caption_bar.append(&label);
    art.add_overlay(&caption_bar);
    content.append(&art);

    button.set_child(Some(&content));

    {
        let pointer_in = Rc::new(Cell::new(false));
        let focus_in = Rc::new(Cell::new(false));
        let focus_expired = Rc::new(Cell::new(false));
        let focus_generation = Rc::new(Cell::new(0u32));
        let update: Rc<dyn Fn()> = {
            let pointer_in = pointer_in.clone();
            let focus_in = focus_in.clone();
            let focus_expired = focus_expired.clone();
            let hover_layer = hover_layer.clone();
            Rc::new(move || {
                let active = pointer_in.get() || (focus_in.get() && !focus_expired.get());
                crate::animate_card_opacity(
                    hover_layer.upcast_ref(),
                    if active { 1.0 } else { 0.0 },
                );
            })
        };
        let motion = gtk::EventControllerMotion::new();
        {
            let pointer_in = pointer_in.clone();
            let update = update.clone();
            motion.connect_enter(move |_, _, _| {
                pointer_in.set(true);
                update();
            });
        }
        {
            let pointer_in = pointer_in.clone();
            let update = update.clone();
            motion.connect_leave(move |_| {
                pointer_in.set(false);
                update();
            });
        }
        button.add_controller(motion);
        let focus = gtk::EventControllerFocus::new();
        {
            let focus_in = focus_in.clone();
            let focus_expired = focus_expired.clone();
            let focus_generation = focus_generation.clone();
            let update = update.clone();
            focus.connect_enter(move |_| {
                focus_in.set(true);
                focus_expired.set(false);
                let generation = focus_generation.get() + 1;
                focus_generation.set(generation);
                update();
                let focus_in = focus_in.clone();
                let focus_expired = focus_expired.clone();
                let focus_generation = focus_generation.clone();
                let update = update.clone();
                gtk::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(3000),
                    move || {
                        if focus_generation.get() == generation && focus_in.get() {
                            focus_expired.set(true);
                            update();
                        }
                    },
                );
            });
        }
        {
            let focus_in = focus_in.clone();
            let update = update.clone();
            focus.connect_leave(move |_| {
                focus_in.set(false);
                update();
            });
        }
        button.add_controller(focus);
    }

    let card = SlotCard {
        button: button.clone(),
        key: key.to_string(),
        picture,
        spinner_slot,
        empty_label,
        load_generation: Rc::new(Cell::new(0)),
        shown_url: Rc::new(RefCell::new(None)),
    };
    // Start on the loading state; the caller swaps in the artwork once the
    // catalog or a picked variant is available.
    card.show(None, &BTreeMap::new());

    button.connect_clicked(move |_| on_click());
    card
}

fn load_picture(
    picture: &gtk::Picture,
    spinner: Option<&adw::Spinner>,
    empty_label: Option<&gtk::Label>,
    url: &str,
    generation: Option<(Rc<Cell<u64>>, u64)>,
) {
    if url.starts_with("http") {
        // Spin in the well until the bytes are decoded, then swap in the image,
        // so a slot is never a blank rectangle while its picture is in flight.
        if let Some(spinner) = spinner {
            spinner.set_visible(true);
        }
        let picture = picture.clone();
        let spinner = spinner.cloned();
        let empty_label = empty_label.cloned();
        ui_common::load_texture_async(url.to_string(), move |texture| {
            if let Some((counter, generation)) = &generation
                && counter.get() != *generation
            {
                // A newer picture was requested after this fetch started;
                // leave the well to that load.
                return;
            }
            ui_common::set_picture_from_texture(&picture, texture.as_ref());
            if let Some(spinner) = spinner {
                spinner.set_visible(false);
            }
            // A URL that exists but cannot be fetched or decoded leaves the
            // well empty, which reads exactly like "still loading" unless it is
            // labelled.
            if texture.is_none()
                && let Some(label) = empty_label
            {
                picture.set_visible(false);
                label.set_visible(true);
            }
        });
    } else {
        ui_common::set_picture_from_path(picture, Some(std::path::Path::new(url)));
        if let Some(spinner) = spinner {
            spinner.set_visible(false);
        }
    }
}

/// Scroll the picker so the tile at `index` is centred in its scroller.
/// Bounds are taken relative to the scroller itself, so the current scroll
/// value plus the child's offset from the scroller's top edge gives the
/// content coordinate to aim at. Returns quietly while the picker is still
/// hidden behind the preview (no allocation to measure yet); the caller
/// retries shortly after the preview closes.
fn scroll_tile_to_index(
    tiles: &Rc<RefCell<Vec<gtk::Button>>>,
    scroller: &gtk::ScrolledWindow,
    index: usize,
) {
    let Some(tile) = tiles.borrow().get(index).cloned() else {
        return;
    };
    let Some(bounds) = tile.compute_bounds(scroller) else {
        return;
    };
    scroll_tile_bounds_into_view(scroller, bounds);
}

/// Keep retrying the scroll until the picker is visible again and has
/// its real allocation. Right after the preview closes the picker dialog
/// may still be un-mapped, so a one-shot scroll measures nothing and gives
/// up; once the sheet is laid out the tile scrolls into the middle.
fn scroll_tile_when_ready(
    tiles: &Rc<RefCell<Vec<gtk::Button>>>,
    scroller: &gtk::ScrolledWindow,
    index: usize,
) {
    let Some(tile) = tiles.borrow().get(index).cloned() else {
        return;
    };
    let tiles = tiles.clone();
    let scroller = scroller.clone();
    crate::flow_keys::when_widget_ready(
        tile.upcast_ref(),
        Rc::new(move || {
            if scroller.is_mapped() && scroller.height() > 0 {
                scroll_tile_to_index(&tiles, &scroller, index);
            }
        }),
    );
}

fn scroll_tile_bounds_into_view(scroller: &gtk::ScrolledWindow, bounds: gtk::graphene::Rect) {
    let adjustment = scroller.vadjustment();
    let viewport_height = f64::from(scroller.height());
    if viewport_height <= 0.0 {
        return;
    }
    let target = adjustment.value() + f64::from(bounds.y()) + f64::from(bounds.height()) / 2.0
        - viewport_height / 2.0;
    let max = (adjustment.upper() - adjustment.page_size()).max(0.0);
    adjustment.set_value(target.clamp(0.0, max));
}

pub struct PickerHandle;

struct PickerInner {
    fill: Rc<dyn Fn(&ArtworkCatalog)>,
}

#[allow(clippy::too_many_arguments)]
fn build_picker_inner(
    builder: &gtk::Builder,
    parent: &adw::Dialog,
    key: &str,
    current: Option<PickerCurrent>,
    on_pick: Rc<dyn Fn(String)>,
    on_preview_change: PreviewChangeFn,
    close: Rc<dyn Fn()>,
    show_placeholders: bool,
) -> PickerInner {
    let wrap: adw::WrapBox = builder.object("picker_wrap").expect("picker wrap");
    let scroller: gtk::ScrolledWindow = builder.object("picker_scroller").expect("picker scroller");
    let empty: adw::StatusPage = builder.object("picker_empty").expect("picker empty");
    if show_placeholders {
        populate_placeholder_tiles(&wrap, key);
        empty.set_visible(false);
    }
    let on_use_with_close: Rc<dyn Fn(String)> = {
        let on_pick = on_pick.clone();
        Rc::new(move |url| {
            on_pick(url);
            close();
        })
    };
    let tiles: Rc<RefCell<Vec<gtk::Button>>> = Rc::new(RefCell::new(Vec::new()));
    // The tile the picker currently points at: the confirmed choice at open,
    // then wherever arrow keys or the preview browsing moved focus.
    let focused_index = Rc::new(Cell::new(0usize));
    // The variant the preview was last showing. Closing the preview gives
    // focus back to the tile that had it before, which fires the focus
    // tracker and would otherwise reset the index to the tile the picker
    // was opened on; keeping the viewed index apart lets the scroll and
    // focus land on the variant the user actually left on.
    let viewed_index = Rc::new(Cell::new(0usize));
    let populated = Rc::new(Cell::new(false));
    let fill: Rc<dyn Fn(&ArtworkCatalog)> = {
        let parent = parent.clone();
        let key = key.to_string();
        let wrap = wrap.clone();
        let scroller = scroller.clone();
        let empty = empty.clone();
        let tiles = tiles.clone();
        let focused_index = focused_index.clone();
        let viewed_index = viewed_index.clone();
        let on_use_with_close = on_use_with_close.clone();
        let on_preview_change = on_preview_change.clone();
        let populated = populated.clone();
        Rc::new(move |catalog: &ArtworkCatalog| {
            if populated.replace(true) {
                return;
            }
            let items = picker_items(&key, catalog);
            while let Some(child) = wrap.first_child() {
                child.unparent();
            }
            if items.is_empty() {
                empty.set_title(&tr("No variants available"));
                empty.set_visible(true);
                scroller.set_visible(false);
                return;
            }
            scroller.set_visible(true);
            empty.set_visible(false);
            #[cfg(debug_assertions)]
            crate::flow_keys::trace(&format!(
                "picker open key={} items={} current={}",
                key,
                items.len(),
                current.is_some()
            ));
            for (index, item) in items.iter().enumerate() {
                let is_current = current
                    .as_ref()
                    .is_some_and(|current| current.matches(item));
                let button = picker_tile(item, is_current, &key);
                tiles
                    .borrow_mut()
                    .push(button.clone().upcast::<gtk::Button>());
                let items_for_click = items.clone();
                let on_pick = on_use_with_close.clone();
                let parent = parent.clone();
                let key_for_click = key.clone();
                let focus_controller = gtk::EventControllerFocus::new();
                {
                    let focused_index = focused_index.clone();
                    focus_controller.connect_enter(move |_| focused_index.set(index));
                }
                button.add_controller(focus_controller);
                button.connect_clicked({
                    let tiles = tiles.clone();
                    let scroller = scroller.clone();
                    let focused_index = focused_index.clone();
                    let viewed_index = viewed_index.clone();
                    let on_preview_change = on_preview_change.clone();
                    move |_| {
                        // The preview reports every variant it lands on, so
                        // the picker behind it follows along with focus and
                        // scroll. Browsing only moves that focus: the
                        // confirmed choice keeps its active mark until the
                        // user actually presses Enter or the Use button in
                        // the preview. Escape and Back therefore leave the
                        // slot's artwork unchanged.
                        let used = Rc::new(Cell::new(false));
                        let on_use_tracked: Rc<dyn Fn(String)> = {
                            let used = used.clone();
                            let on_pick = on_pick.clone();
                            Rc::new(move |url| {
                                used.set(true);
                                on_pick(url);
                            })
                        };
                        let on_view_change: Rc<dyn Fn(usize)> = {
                            let tiles = tiles.clone();
                            let scroller = scroller.clone();
                            let focused_index = focused_index.clone();
                            let viewed_index = viewed_index.clone();
                            let on_preview_change = on_preview_change.clone();
                            let items = items_for_click.clone();
                            Rc::new(move |viewed| {
                                viewed_index.set(viewed);
                                focused_index.set(viewed);
                                scroll_tile_to_index(&tiles, &scroller, viewed);
                                // Live-apply the viewed variant on the
                                // background slot card, without confirming
                                // it: closing the preview unused restores
                                // the confirmed artwork.
                                on_preview_change(
                                    items
                                        .get(viewed)
                                        .map(|item| (item.thumb.clone(), item.url.clone())),
                                );
                            })
                        };
                        let preview = open_preview_dialog(
                            &parent,
                            &key_for_click,
                            items_for_click.clone(),
                            index,
                            on_use_tracked,
                            on_view_change,
                        );
                        let tiles = tiles.clone();
                        let scroller = scroller.clone();
                        let viewed_for_closed = viewed_index.clone();
                        let used_for_closed = used.clone();
                        let on_preview_change_for_closed = on_preview_change.clone();
                        preview.connect_closed(move |_| {
                            if !used_for_closed.get() {
                                on_preview_change_for_closed(None);
                            }
                            let viewed = viewed_for_closed.get();
                            if let Some(tile) = tiles.borrow().get(viewed).cloned() {
                                crate::flow_keys::focus_when_ready(tile.upcast(), "picker tile");
                            }
                            scroll_tile_when_ready(&tiles, &scroller, viewed);
                        });
                    }
                });
                // Each card carries its own Apply button in its bottom-right
                // corner, overlaying the tile button so a click there
                // confirms this variant directly instead of opening the
                // preview.
                let apply_button = gtk::Button::with_label(&tr("Apply"));
                apply_button.add_css_class("suggested-action");
                apply_button.set_halign(gtk::Align::End);
                apply_button.set_valign(gtk::Align::Start);
                apply_button.set_margin_top(6);
                apply_button.set_margin_end(6);
                {
                    let on_use_for_apply = on_use_with_close.clone();
                    let on_preview_change = on_preview_change.clone();
                    let thumb_url = item.thumb.clone();
                    let url = item.url.clone();
                    apply_button.connect_clicked(move |_| {
                        // Show this card's already-loaded thumbnail on the
                        // background slot at once, then confirm the choice.
                        on_preview_change(Some((thumb_url.clone(), url.clone())));
                        on_use_for_apply(url.clone());
                    });
                }
                let card_overlay = gtk::Overlay::new();
                card_overlay.set_child(Some(&button));
                card_overlay.add_overlay(&apply_button);
                wrap.append(&card_overlay);
            }
            wrap.set_focusable(false);
            crate::flow_keys::install_grid_arrow_keys(&wrap, tiles.clone());
            #[cfg(debug_assertions)]
            if std::env::var_os("NONSTEAM_TEST_OPEN_PREVIEW").is_some() {
                let parent = parent.clone();
                let key = key.clone();
                let items = items.clone();
                let on_pick = on_use_with_close.clone();
                let on_preview_change = on_preview_change.clone();
                gtk::glib::timeout_add_seconds_local_once(1, move || {
                    let used = Rc::new(Cell::new(false));
                    let on_use_tracked: Rc<dyn Fn(String)> = {
                        let used = used.clone();
                        let on_pick = on_pick.clone();
                        Rc::new(move |url| {
                            used.set(true);
                            on_pick(url);
                        })
                    };
                    let on_view_change: Rc<dyn Fn(usize)> = {
                        let items = items.clone();
                        let on_preview_change = on_preview_change.clone();
                        Rc::new(move |viewed| {
                            on_preview_change(
                                items
                                    .get(viewed)
                                    .map(|item| (item.thumb.clone(), item.url.clone())),
                            );
                        })
                    };
                    let start = std::env::var("NONSTEAM_TEST_PREVIEW_START")
                        .ok()
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(0);
                    let preview = open_preview_dialog(
                        &parent,
                        &key,
                        items,
                        start,
                        on_use_tracked,
                        on_view_change,
                    );
                    preview.connect_closed(move |_| {
                        if !used.get() {
                            on_preview_change(None);
                        }
                    });
                });
            }
            // Start on the current choice (or the first tile) so arrows and
            // Enter work as soon as the tiles appear.
            let focus_index = items
                .iter()
                .position(|item| {
                    current
                        .as_ref()
                        .is_some_and(|current| current.matches(item))
                })
                .unwrap_or(0);
            focused_index.set(focus_index);
            viewed_index.set(focus_index);
            if let Some(tile) = tiles.borrow().get(focus_index).cloned() {
                let tile_widget: gtk::Widget = tile.upcast();
                let tiles_for_ready = tiles.clone();
                let scroller_for_ready = scroller.clone();
                crate::flow_keys::when_widget_ready(
                    &tile_widget,
                    Rc::new(move || {
                        if let Some(tile) = tiles_for_ready.borrow().get(focus_index).cloned() {
                            tile.grab_focus();
                        }
                        scroll_tile_to_index(&tiles_for_ready, &scroller_for_ready, focus_index);
                    }),
                );
            }
        })
    };
    PickerInner { fill }
}

pub fn open_picker_dialog(
    parent: &adw::Dialog,
    key: &str,
    catalog: Option<&ArtworkCatalog>,
    current: Option<PickerCurrent>,
    on_pick: Rc<dyn Fn(String)>,
    on_preview_change: PreviewChangeFn,
) -> PickerHandle {
    let spec = artwork::spec(key).expect("known artwork slot");
    let builder = crate::ui_builder("picker");
    let dialog: adw::Dialog = builder.object("picker_dialog").expect("picker dialog");
    let picker_title: adw::WindowTitle = builder.object("picker_title").expect("picker title");
    dialog.set_title(&slot_label(spec.key));
    picker_title.set_title(&slot_label(spec.key));
    let close: Rc<dyn Fn()> = {
        let dialog = dialog.clone();
        Rc::new(move || {
            dialog.close();
        })
    };
    let inner = build_picker_inner(
        &builder,
        parent,
        key,
        current,
        on_pick,
        on_preview_change,
        close,
        catalog.is_none(),
    );
    if let Some(root) = dialog.child() {
        crate::flow_keys::install_enter_activates_button(&root);
    }
    if let Some(catalog) = catalog {
        (inner.fill)(catalog);
    }
    crate::present_dialog("artwork-picker", &dialog, parent);
    drop(dialog);
    PickerHandle
}

#[derive(Clone)]
pub struct PickerPageHandle {
    page: adw::NavigationPage,
    fill: Rc<dyn Fn(&ArtworkCatalog)>,
}

impl PickerPageHandle {
    pub fn page(&self) -> adw::NavigationPage {
        self.page.clone()
    }

    /// Fill the picker once the catalog arrives, if it was opened while the
    /// catalog was still loading.
    pub fn set_catalog(&self, catalog: &ArtworkCatalog) {
        (self.fill)(catalog);
    }
}

/// The picker as a navigation step inside Add Game instead of a stacked
/// dialog: the template dialog's toolbar becomes the page body and the
/// navigation view supplies the back button.
#[allow(clippy::too_many_arguments)]
pub fn open_picker_page(
    navigation: &adw::NavigationView,
    parent: &adw::Dialog,
    key: &str,
    catalog: Option<&ArtworkCatalog>,
    current: Option<PickerCurrent>,
    on_pick: Rc<dyn Fn(String)>,
    on_preview_change: PreviewChangeFn,
    refit_dialog: bool,
) -> PickerPageHandle {
    let spec = artwork::spec(key).expect("known artwork slot");
    let builder = crate::ui_builder("picker-page");
    let page: adw::NavigationPage = builder.object("picker_page").expect("picker page");
    let picker_title: adw::WindowTitle = builder.object("picker_title").expect("picker title");
    page.set_title(&slot_label(spec.key));
    picker_title.set_title(&slot_label(spec.key));
    let popped = Rc::new(Cell::new(false));
    {
        let popped = popped.clone();
        let parent = parent.clone();
        page.connect_hidden(move |_| {
            popped.set(true);
            if refit_dialog {
                ui_common::fit_dialog_to_content_later(&parent);
            } else {
                ui_common::pin_dialog_height(&parent);
            }
        });
    }
    let close: Rc<dyn Fn()> = {
        let navigation = navigation.clone();
        let popped = popped.clone();
        Rc::new(move || {
            if !popped.replace(true) {
                navigation.pop();
            }
        })
    };
    let inner = build_picker_inner(
        &builder,
        parent,
        key,
        current,
        on_pick,
        on_preview_change,
        close,
        catalog.is_none(),
    );
    if let Some(root) = page.child() {
        crate::flow_keys::install_enter_activates_button(&root);
    }
    if let Some(catalog) = catalog {
        (inner.fill)(catalog);
    }
    if !refit_dialog {
        ui_common::pin_dialog_height(parent);
    }
    navigation.push(&page);
    if refit_dialog {
        ui_common::fit_dialog_to_content_later(parent);
    } else {
        ui_common::pin_dialog_height(parent);
    }
    PickerPageHandle {
        page,
        fill: inner.fill,
    }
}

#[derive(Clone)]
pub(crate) struct PreviewItem {
    pub(crate) url: String,
    pub(crate) thumb: String,
    pub(crate) title: String,
    pub(crate) dimensions: String,
    /// Cheap identity of the source URL, matched against the saved tag of
    /// the applied artwork even when SteamGridDB inserts new variants.
    pub(crate) tag: u64,
}

/// Live-preview report from the picker to the background slot card:
/// `Some((thumb, full))` to show that variant now, `None` to restore the
/// confirmed artwork after a cancelled preview.
pub(crate) type PreviewChangeFn = Rc<dyn Fn(Option<(String, String)>)>;

fn picker_items(key: &str, catalog: &ArtworkCatalog) -> Vec<PreviewItem> {
    // Some sources (the official logo) carry no pixel dimensions at all.
    // Formatting those zeroes would label the tile "0×0", so unknown sizes
    // become an empty string and the labels that show them hide instead.
    fn dimension_text(width: u32, height: u32) -> String {
        if width > 0 && height > 0 {
            format!("{width}×{height}")
        } else {
            String::new()
        }
    }
    let mut items = Vec::<PreviewItem>::new();
    if let Some(official) = catalog.official.get(key) {
        items.push(PreviewItem {
            url: official.url.clone(),
            thumb: official.thumb.clone(),
            title: tr("Steam official"),
            dimensions: dimension_text(official.width, official.height),
            tag: artwork::artwork_tag(&official.url),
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
            dimensions: dimension_text(asset.width, asset.height),
            tag: artwork::artwork_tag(&asset.url),
        });
    }
    items
}

/// Empty placeholder tiles shown while the catalog is still loading: the
/// normal picker card shell with its art well swapped for a spinner.
fn populate_placeholder_tiles(wrap: &adw::WrapBox, key: &str) {
    let (tile_width, _tile_height, _well_width, _well_height) = picker_tile_size(key);
    let columns = ((660 + 12) / (tile_width + 12)).clamp(1, 4) as usize;
    for _ in 0..columns * 2 {
        wrap.append(&picker_placeholder_tile(key));
    }
    wrap.set_focusable(false);
}

fn open_preview_dialog(
    parent: &adw::Dialog,
    key: &str,
    items: Vec<PreviewItem>,
    start_index: usize,
    on_use: Rc<dyn Fn(String)>,
    on_view_change: Rc<dyn Fn(usize)>,
) -> adw::Dialog {
    crate::preview_viewer::open_preview_dialog(
        parent,
        key,
        items,
        start_index,
        on_use,
        on_view_change,
    )
}

struct PickerTileShell {
    button: gtk::ToggleButton,
    overlay: gtk::Overlay,
    picture: gtk::Picture,
    spinner: adw::Spinner,
    caption: gtk::Label,
}

/// The card and art well every picker tile shares, so the catalog-loading
/// placeholders and the real tiles have exactly the same layout. The image
/// fills the tile and the label sits in a black bottom bar over it.
fn picker_tile_shell(key: &str) -> PickerTileShell {
    // Built in code with the fixed-measure SlotWell, like slot cards: a
    // plain box well measures at the picture's texture size, which made
    // tile and row sizes (and with them the picker sheet height) depend on
    // each variant's pixel dimensions instead of the designed tile size.
    let (tile_width, tile_height, well_width, well_height) = picker_tile_size(key);
    let button = gtk::ToggleButton::new();
    button.add_css_class("card");
    button.add_css_class("picker-tile");
    button.set_overflow(gtk::Overflow::Hidden);
    // The WrapBox lays every child out at its natural size, so the tile pins
    // its exact width and height with a size request.
    button.set_size_request(tile_width, tile_height);

    let overlay = gtk::Overlay::new();
    overlay.set_margin_top(8);
    overlay.set_margin_bottom(8);
    overlay.set_margin_start(8);
    overlay.set_margin_end(8);
    overlay.set_overflow(gtk::Overflow::Hidden);
    overlay.add_css_class("rounded-art");

    let well = SlotWell::new();
    well.set_size_request(well_width, well_height);
    well.set_hexpand(true);
    well.set_vexpand(true);
    well.set_halign(gtk::Align::Fill);
    well.set_valign(gtk::Align::Fill);
    well.set_overflow(gtk::Overflow::Hidden);
    well.add_css_class("rounded-art");

    let picture = gtk::Picture::new();
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    picture.set_can_shrink(true);
    picture.set_content_fit(if matches!(key, "portrait" | "logo" | "icon") {
        gtk::ContentFit::Contain
    } else {
        gtk::ContentFit::Cover
    });
    well.set_child(&picture);

    let spinner = adw::Spinner::new();
    spinner.set_size_request(24, 24);
    spinner.set_halign(gtk::Align::Center);
    spinner.set_valign(gtk::Align::Center);
    spinner.set_visible(true);
    well.add_overlay(&spinner);
    overlay.set_child(Some(&well));

    let caption_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    caption_bar.set_halign(gtk::Align::Fill);
    caption_bar.set_valign(gtk::Align::End);
    caption_bar.set_can_target(false);
    caption_bar.add_css_class("media-caption");
    let caption = gtk::Label::new(None);
    caption.set_xalign(0.0);
    caption.set_hexpand(true);
    caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    caption.set_single_line_mode(true);
    caption.set_max_width_chars(1);
    caption.add_css_class("caption");
    caption_bar.append(&caption);
    overlay.add_overlay(&caption_bar);
    button.set_child(Some(&overlay));
    PickerTileShell {
        button,
        overlay,
        picture,
        spinner,
        caption,
    }
}

fn picker_placeholder_tile(key: &str) -> gtk::Widget {
    let shell = picker_tile_shell(key);
    shell.button.set_can_target(false);
    // Keep the bottom bar in place without showing text while loading.
    shell.caption.set_opacity(0.0);
    shell.button.upcast()
}

fn picker_tile(item: &PreviewItem, selected: bool, key: &str) -> gtk::ToggleButton {
    let shell = picker_tile_shell(key);
    let button = shell.button;
    // Hovering a card (including its number/dimensions row) shows the full
    // label in a stock Adwaita tooltip when the caption is ellipsized.
    let tooltip = if item.dimensions.is_empty() {
        item.title.clone()
    } else {
        format!("{} · {}", item.title, item.dimensions)
    };
    button.set_tooltip_text(Some(&tooltip));
    // A toggle in its checked state is how Adwaita marks the current choice,
    // so the tile needs no style class of its own. The checked mark belongs
    // only to that confirmed choice: a click or Enter on a tile opens the
    // preview, which is a browse, and Escape confirms nothing. GtkToggleButton
    // flips its own state on activation, so any flip that is not the initial
    // confirmed value is reverted; otherwise a cancelled browse would leave a
    // checked tile behind and every further click would stack another one.
    button.set_active(selected);
    {
        let reverting = Rc::new(Cell::new(false));
        let reverting_for_toggled = reverting.clone();
        button.connect_toggled(move |button| {
            if reverting_for_toggled.get() {
                return;
            }
            if button.is_active() != selected {
                reverting_for_toggled.set(true);
                button.set_active(selected);
                reverting_for_toggled.set(false);
            }
        });
    }

    // The title and dimensions share the black bottom bar over the art,
    // with the full label still available from the tooltip when ellipsized.
    let caption = if item.dimensions.is_empty() {
        item.title.clone()
    } else {
        format!("{} · {}", item.title, item.dimensions)
    };
    shell.caption.set_label(&caption);
    if selected {
        let badge = gtk::Image::from_icon_name("object-select-symbolic");
        badge.add_css_class("picker-current-badge");
        badge.set_halign(gtk::Align::Start);
        badge.set_valign(gtk::Align::Start);
        badge.set_margin_top(6);
        badge.set_margin_start(6);
        badge.set_can_target(false);
        shell.overlay.add_overlay(&badge);
    }

    load_picture(
        &shell.picture,
        Some(&shell.spinner),
        None,
        &item.thumb,
        None,
    );
    button
}
