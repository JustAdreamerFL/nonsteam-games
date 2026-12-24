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

/// Candidate identities in priority order, independent of catalogue order.
/// The disk file is the only reliable fallback for untracked artwork.
#[derive(Clone, Default)]
pub struct PickerCurrent {
    tags: Vec<u64>,
    pub(crate) local_path: Option<String>,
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
    }

    pub fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.local_path.is_none()
    }

    fn selected_index(&self, items: &[PreviewItem]) -> Option<usize> {
        self.tags
            .iter()
            .find_map(|tag| items.iter().position(|item| item.tag == *tag))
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

fn picker_tile_size(key: &str) -> (i32, i32) {
    match key {
        "wide" => (300, 140),
        "hero" => (300, 97),
        "portrait" => (196, 294),
        "logo" => (244, 146),
        "icon" => (176, 176),
        _ => (220, 146),
    }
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
const SLOT_CARD_CHROME_HEIGHT: i32 = 0;
const SLOT_GRID_GAP: i32 = 10;

/// Layout rectangles for the five slot cards in visual order: Library card
/// (wide) and Hero banner full-width and stacked first, then Shortcut icon,
/// Portrait capsule and Logo side by side. Every type keeps its own aspect
/// ratio and therefore its own height; widths only shrink when the sheet is
/// narrower than the 600 px design, never grow past it, so extra horizontal
/// space no longer stretches the cards taller.
fn slot_card_height_for(card_w: i32, ratio_w: f64, ratio_h: f64) -> i32 {
    let well_w = card_w.max(1);
    ((f64::from(well_w) * ratio_h / ratio_w).round() as i32).max(1) + SLOT_CARD_CHROME_HEIGHT
}

/// Hero spans the grid, with the portrait next to the library card and a
/// compact icon/logo row. Narrow sheets stack Hero and Library above the rest.
fn artwork_slot_rects(width: i32) -> [(i32, i32, i32, i32); 5] {
    let used = width.clamp(1, SLOT_GRID_DESIGN_WIDTH);
    let x = (width - used) / 2;
    let gap = SLOT_GRID_GAP.min(used / 8);
    let height = slot_card_height_for;
    let hero_h = height(used, 1920.0, 620.0);
    let y = hero_h + gap;
    let left = (used * 34 / 100).max(1);
    let right = (used - left - gap).max(1);
    let rx = x + left + gap;
    if used >= 480 {
        let wide_h = height(right, 920.0, 430.0);
        let utility_y = y + wide_h + gap;
        let icon = (right * 31 / 100).max(1);
        let logo = (right - icon - gap).max(1);
        [
            (rx, y, right, wide_h),
            (x, 0, used, hero_h),
            (rx, utility_y, icon, icon),
            (x, y, left, height(left, 600.0, 900.0)),
            (rx + icon + gap, utility_y, logo, height(logo, 224.0, 134.0)),
        ]
    } else {
        let wide_h = height(used, 920.0, 430.0);
        let lower_y = y + wide_h + gap;
        let icon = (right * 55 / 100).max(1);
        [
            (x, y, used, wide_h),
            (x, 0, used, hero_h),
            (rx, lower_y + height(right, 224.0, 134.0) + gap, icon, icon),
            (x, lower_y, left, height(left, 600.0, 900.0)),
            (rx, lower_y, right, height(right, 224.0, 134.0)),
        ]
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn artwork_layout_reflows_without_overlap() {
        for width in [300, 360, 425, 479, 480, 530, 600, 760, 1050] {
            let rects = artwork_slot_rects(width);
            for (i, &(x, y, w, h)) in rects.iter().enumerate() {
                assert!(x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= width);
                for &(xx, yy, ww, hh) in &rects[..i] {
                    assert!(x + w <= xx || xx + ww <= x || y + h <= yy || yy + hh <= y);
                }
            }
            assert_eq!(rects[1].1, 0);
            assert_eq!(rects[0].0 == rects[1].0, width < 480);
        }
    }

    #[test]
    fn matching_prefers_recorded_tag_over_earlier_legacy_candidate() {
        let item = |url: &str| PreviewItem {
            url: url.into(),
            thumb: String::new(),
            title: String::new(),
            dimensions: String::new(),
            tag: artwork::artwork_tag(url),
        };
        let current = {
            let mut ids = PickerCurrent::from_url("picked");
            ids.add_url("old");
            ids
        };
        assert_eq!(
            current.selected_index(&[item("old"), item("picked")]),
            Some(1)
        );
        assert_eq!(current.selected_index(&[item("new"), item("old")]), Some(1));
        assert_eq!(current.selected_index(&[item("new")]), None);
    }
}

fn slot_grid_height(width: i32, count: usize) -> i32 {
    let rects = artwork_slot_rects(width);
    rects
        .iter()
        .take(count)
        .map(|(_, y, _, h)| *y + *h)
        .max()
        .unwrap_or(0)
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
    fn request_mode(&self) -> gtk::SizeRequestMode {
        gtk::SizeRequestMode::HeightForWidth
    }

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
        let rects = artwork_slot_rects(width);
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

    let button = crate::art_card::ArtCard::for_artwork_slot(&slot_label(spec.key), &well).button();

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
        let url_for_log = url.to_string();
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
                crate::flow_keys::trace(&format!("texture failed {url_for_log}"));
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
    // Reflow rows, never stretch a tile to consume the remaining width.
    wrap.set_justify(adw::JustifyMode::None);
    wrap.set_justify_last_line(false);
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
            let saved = current.as_ref();
            let selected_index = saved.and_then(|saved| saved.selected_index(&items));
            let search_path = saved
                .and_then(|saved| saved.local_path.clone())
                .filter(|_| selected_index.is_none());
            let interacted = Rc::new(Cell::new(false));
            if search_path.is_some() {
                let click = gtk::GestureClick::new();
                click.set_propagation_phase(gtk::PropagationPhase::Capture);
                let flag = interacted.clone();
                click.connect_pressed(move |gesture, _, _, _| {
                    flag.set(true);
                    gesture.set_state(gtk::EventSequenceState::Denied);
                });
                scroller.add_controller(click);
                let keys = gtk::EventControllerKey::new();
                keys.set_propagation_phase(gtk::PropagationPhase::Capture);
                let flag = interacted.clone();
                keys.connect_key_pressed(move |_, _, _, _| {
                    flag.set(true);
                    glib::Propagation::Proceed
                });
                scroller.add_controller(keys);
                let scroll =
                    gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
                scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
                let flag = interacted.clone();
                scroll.connect_scroll(move |_, _, _| {
                    flag.set(true);
                    glib::Propagation::Proceed
                });
                scroller.add_controller(scroll);
            }
            let mut markers = Vec::new();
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
                "picker open key={key} items={} selected={selected_index:?}",
                items.len(),
            ));
            let items = Rc::new(items);
            for (index, item) in items.iter().enumerate() {
                let (button, mark) = picker_tile(item, selected_index == Some(index), &key);
                markers.push(mark);
                tiles.borrow_mut().push(button.clone());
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
                            items_for_click.as_ref().clone(),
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
                // Each card carries its own Apply button in its top-right
                // corner, overlaying the tile button so a click there
                // confirms this variant directly instead of opening the
                // preview.
                let apply_button = gtk::Button::from_icon_name("document-save-symbolic");
                let apply_label = tr("Apply");
                apply_button.set_tooltip_text(Some(&apply_label));
                apply_button.update_property(&[gtk::accessible::Property::Label(&apply_label)]);
                apply_button.add_css_class("osd");
                apply_button.add_css_class("circular");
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
                card_overlay.set_halign(gtk::Align::Center);
                card_overlay.set_valign(gtk::Align::Start);
                card_overlay.set_child(Some(&button));
                card_overlay.add_overlay(&apply_button);
                wrap.append(&card_overlay);
            }
            if let Some(path) = search_path {
                let candidates = items
                    .iter()
                    .map(|item| (item.thumb.clone(), item.url.clone()))
                    .collect::<Vec<_>>();
                let tiles_weak = tiles
                    .borrow()
                    .iter()
                    .map(|tile| tile.downgrade())
                    .collect::<Vec<_>>();
                let scroller_weak = scroller.downgrade();
                let key = key.clone();
                ui_common::run_async(
                    move || artwork::find_catalog_image(&key, &path, &candidates),
                    move |found| {
                        crate::flow_keys::trace(&format!("picker image match={found:?}"));
                        let (Some(index), Some(scroller)) = (found, scroller_weak.upgrade()) else {
                            return;
                        };
                        let Some(tile) = tiles_weak[index].upgrade() else {
                            return;
                        };
                        markers[index](true);
                        if !interacted.get() && scroller.is_mapped() {
                            tile.grab_focus();
                        }
                    },
                );
            }
            #[cfg(debug_assertions)]
            if std::env::var_os("NONSTEAM_TEST_PICKER_GEOMETRY").is_some() {
                let last_width = Cell::new(0);
                wrap.add_tick_callback(move |wrap, _| {
                    let width = wrap.width();
                    if width > 0 && width != last_width.get() {
                        let sizes =
                            std::iter::successors(wrap.first_child(), |tile| tile.next_sibling())
                                .map(|tile| (tile.width(), tile.height()))
                                .collect::<Vec<_>>();
                        if sizes.iter().all(|&(w, h)| w > 0 && h > 0) {
                            last_width.set(width);
                            crate::flow_keys::trace(&format!(
                                "picker geometry width={width} tiles={sizes:?}"
                            ));
                        }
                    }
                    glib::ControlFlow::Continue
                });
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
                        items.as_ref().clone(),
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
            let focus_index = selected_index.unwrap_or(0);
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
                            let _focused = tile.grab_focus();
                            #[cfg(debug_assertions)]
                            crate::flow_keys::trace(&format!(
                                "picker focus index={focus_index} accepted={_focused}"
                            ));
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
    let (tile_width, _) = picker_tile_size(key);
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
    card: crate::art_card::ArtCard,
    picture: gtk::Picture,
    spinner: adw::Spinner,
}

/// One fixed-size ArtCard shell for both loading and loaded tiles.
fn picker_tile_shell(key: &str, caption: &str) -> PickerTileShell {
    let (tile_width, tile_height) = picker_tile_size(key);
    let well = SlotWell::new();
    well.set_size_request(tile_width, tile_height);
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
    picture.set_content_fit(gtk::ContentFit::Cover);
    well.set_child(&picture);

    let spinner = adw::Spinner::new();
    spinner.set_size_request(24, 24);
    spinner.set_halign(gtk::Align::Center);
    spinner.set_valign(gtk::Align::Center);
    spinner.set_visible(true);
    well.add_overlay(&spinner);
    let card = crate::art_card::ArtCard::for_picker(caption, &well);
    let button = card.button();
    button.set_size_request(tile_width, tile_height);
    button.set_halign(gtk::Align::Center);
    button.set_valign(gtk::Align::Start);
    PickerTileShell {
        card,
        picture,
        spinner,
    }
}

fn picker_placeholder_tile(key: &str) -> gtk::Widget {
    let shell = picker_tile_shell(key, "");
    let button = shell.card.button();
    button.set_can_target(false);
    button.set_focusable(false);
    button.upcast()
}

type PickerMark = Box<dyn Fn(bool)>;

fn picker_tile(item: &PreviewItem, selected: bool, key: &str) -> (gtk::Button, PickerMark) {
    let shell = picker_tile_shell(key, &item.title);
    let button = shell.card.button();
    // Hovering a card (including its number/dimensions row) shows the full
    // label in a stock Adwaita tooltip when the caption is ellipsized.
    let tooltip = if item.dimensions.is_empty() {
        item.title.clone()
    } else {
        format!("{} · {}", item.title, item.dimensions)
    };
    button.set_tooltip_text(Some(&tooltip));
    let badge = gtk::Image::from_icon_name("object-select-symbolic");
    badge.add_css_class("picker-current-badge");
    badge.set_halign(gtk::Align::Start);
    badge.set_valign(gtk::Align::Start);
    badge.set_margin_top(6);
    badge.set_margin_start(6);
    badge.set_can_target(false);
    badge.set_visible(selected);
    shell.card.add_decoration(&badge);
    let button_weak = button.downgrade();
    let badge_weak = badge.downgrade();
    let marker = Box::new(move |selected| {
        if let Some(button) = button_weak.upgrade() {
            if selected {
                button.update_property(&[gtk::accessible::Property::Description(&tr(
                    "Current artwork",
                ))]);
            } else {
                button.reset_property(gtk::AccessibleProperty::Description);
            }
        }
        if let Some(badge) = badge_weak.upgrade() {
            badge.set_visible(selected);
        }
    });

    marker(selected);
    load_picture(
        &shell.picture,
        Some(&shell.spinner),
        None,
        &item.thumb,
        None,
    );
    (button, marker)
}
