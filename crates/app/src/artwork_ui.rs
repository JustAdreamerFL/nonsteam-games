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
        let mut game = by_steam.filter(|game| sgdb::same_game_name(&game.name, name));
        if game.is_none()
            && let Ok(matches) = sgdb::autocomplete(name)
        {
            game = sgdb::best_named_match(name, matches);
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

fn picker_tile_size(key: &str) -> (i32, i32, i32, i32) {
    match key {
        "wide" | "hero" => (300, 220, 284, 150),
        "portrait" => (180, 300, 153, 225),
        _ => (220, 210, 204, 140),
    }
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

const SLOT_WELL_WIDTH: i32 = 174;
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
            // An unset dimension measures at zero so the parent allocates
            // it freely (the edit dialog preview well fixes only its
            // height and fills the row width); a set dimension is exact.
            gtk::Orientation::Horizontal => (request_width.max(0), request_width.max(0), 0, 0),
            gtk::Orientation::Vertical => {
                let height = if request_height > 0 {
                    request_height
                } else {
                    SLOT_WELL_HEIGHT
                };
                (height, height, 0, 0)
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
}

impl SlotCard {
    pub fn button(&self) -> gtk::Button {
        self.button.clone()
    }

    /// Show this slot's artwork from the catalog and the current choices, the
    /// "No artwork" label when the slot has none, or the loading spinner while
    /// the catalog is still missing.
    pub fn show(&self, catalog: Option<&ArtworkCatalog>, choices: &BTreeMap<String, String>) {
        match catalog {
            Some(catalog) => match selected_url(catalog, choices, &self.key) {
                Some(url) => {
                    self.empty_label.set_visible(false);
                    self.picture.set_visible(true);
                    load_picture(
                        &self.picture,
                        Some(&self.spinner_slot),
                        Some(&self.empty_label),
                        &url,
                    );
                }
                None => {
                    // Nothing to show and nothing loading: say so instead of
                    // leaving a bare grey well that reads as "still loading".
                    self.spinner_slot.set_visible(false);
                    self.picture.set_visible(false);
                    self.empty_label.set_visible(true);
                }
            },
            None => {
                self.picture.set_visible(false);
                self.empty_label.set_visible(false);
                self.spinner_slot.set_visible(true);
            }
        }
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
    button.set_size_request(190, 210);
    button.set_tooltip_text(Some(&tr("Change artwork")));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.set_margin_top(8);
    content.set_margin_bottom(8);
    content.set_margin_start(8);
    content.set_margin_end(8);
    content.set_valign(gtk::Align::Fill);

    let well = SlotWell::new();
    well.set_size_request(SLOT_WELL_WIDTH, SLOT_WELL_HEIGHT);
    well.set_valign(gtk::Align::Fill);
    well.set_vexpand(true);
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

    content.append(&well);

    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_single_line_mode(true);
    label.set_size_request(-1, 34);
    label.set_valign(gtk::Align::Start);
    label.add_css_class("caption");
    label.set_label(&slot_label(spec.key));
    content.append(&label);

    button.set_child(Some(&content));

    let card = SlotCard {
        button: button.clone(),
        key: key.to_string(),
        picture,
        spinner_slot,
        empty_label,
    };
    // Start on the loading state; the caller swaps in the artwork once the
    // catalog or a picked variant is available.
    card.show(None, &BTreeMap::new());

    button.connect_clicked(move |_| on_click());
    card
}

/// Width one slot card column needs: the 174 px well plus button padding,
/// at the 10 px row spacing the slot rows use. Three columns is the design
/// width at a full-size dialog; narrower sheets (a bottom-sheet breakout
/// in a small window) get two or one instead of clipping the third column
/// off the right edge, which is what a fixed three-column layout does when
/// the sheet is allocated less than its content width.
const SLOT_COLUMN_WIDTH: i32 = 190;

pub fn slots_columns_for_width(available_width: i32) -> i32 {
    ((available_width + 10) / SLOT_COLUMN_WIDTH).clamp(1, 3)
}

/// Column count to start with, estimated from the window the dialog lives
/// in before the first allocation says the real width. The estimate only
/// has to be right at the common widths; the size-allocate reflow below
/// corrects it on the first frame that disagrees.
pub fn initial_slots_columns(dialog: &adw::Dialog) -> i32 {
    let host = ui_common::dialog_host_width(dialog);
    // A sheet wider than its window breaks out to a bottom sheet spanning
    // the window minus its stage margins; otherwise it keeps its content
    // width.
    let sheet = ui_common::staged_sheet_width(dialog.content_width(), host);
    // Page margins, group margins and the preferences clamp together take
    // roughly 96 px off the sheet width before the rows are measured.
    slots_columns_for_width((sheet - 96).max(SLOT_COLUMN_WIDTH))
}

/// Attach cards to the slots box in centered rows of `columns` cards.
/// The five slots are always the same set, so the rows are simply full
/// rows plus a centered short last row: at three columns that is the
/// 3+2 reverse pyramid (wide on top, the pair centered under the middle
/// card instead of leaving the hole at the bottom right), at two
/// columns 2+2+1 with the last card centered. A grid cannot offset a
/// half column, which is why the rows are boxes now.
pub fn attach_slot_cards(slots: &gtk::Box, cards: &[gtk::Button], columns: i32) {
    while let Some(child) = slots.first_child() {
        slots.remove(&child);
    }
    let columns = columns.max(1) as usize;
    for chunk in cards.chunks(columns) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_halign(gtk::Align::Center);
        for card in chunk {
            card.unparent();
            row.append(card);
        }
        slots.append(&row);
    }
}

/// Keep the slot rows wrapped to the width the sheet is actually
/// allocated. The cards report their texture size as natural width
/// through their pictures, so a wrapping container would put one card
/// per row at every width; instead the rows keep a fixed column count
/// and this watch re-chunks the same cards at a new count whenever the
/// allocated width crosses a threshold. The last row stays centered at
/// every count, so narrowing the window keeps the reverse pyramid.
/// GTK4 has no allocation signal, so the width is polled at the same
/// 120 ms cadence as the window size watcher and stops with the dialog.
/// Re-attaching triggers a resize, but at the new column count the next
/// poll computes the same count and does nothing, so it cannot loop.
pub fn wire_slots_reflow(
    slots: &gtk::Box,
    dialog: &adw::Dialog,
    cards: Rc<RefCell<Vec<gtk::Button>>>,
    columns: Rc<Cell<i32>>,
) {
    let closed = Rc::new(Cell::new(false));
    let closed_flag = closed.clone();
    dialog.connect_closed(move |_| closed_flag.set(true));
    let slots_weak = slots.downgrade();
    let dialog_weak = dialog.downgrade();
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
        if closed.get() {
            return gtk::glib::ControlFlow::Break;
        }
        let Some(slots) = slots_weak.upgrade() else {
            return gtk::glib::ControlFlow::Break;
        };
        // The slots box reports its own natural width when it overflows,
        // so the width that decides the column count is the sheet's
        // allocated width: the rows wrap to what is left of it after the
        // page and group margins, the same estimate the initial count uses.
        let sheet_width = dialog_weak
            .upgrade()
            .and_then(|dialog| dialog.child())
            .map(|child| child.width())
            .unwrap_or(0);
        if sheet_width > 0 {
            let wanted = slots_columns_for_width((sheet_width - 96).max(SLOT_COLUMN_WIDTH));
            if wanted != columns.get() {
                columns.set(wanted);
                attach_slot_cards(&slots, &cards.borrow(), wanted);
            }
        }
        gtk::glib::ControlFlow::Continue
    });
}

fn load_picture(
    picture: &gtk::Picture,
    spinner: Option<&adw::Spinner>,
    empty_label: Option<&gtk::Label>,
    url: &str,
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

/// Start/end margin that centers this slot's tile rows in a sheet of the
/// given width: the flow box's own 18 px template margins plus half the
/// width left over after the widest row. The column spacing between tiles
/// is 12 px.
fn picker_center_margin(sheet_width: i32, tile_width: i32, tile_count: i32) -> i32 {
    let available = (sheet_width - 36).max(0);
    let per_line = ((available + 12) / (tile_width + 12)).clamp(1, 4);
    let in_row = per_line.min(tile_count).max(1);
    let content_width = in_row * tile_width + (in_row - 1) * 12;
    let extra = ((available - content_width) / 2).max(0);
    18 + extra
}

pub fn open_picker_dialog(
    parent: &adw::Dialog,
    key: &str,
    catalog: &ArtworkCatalog,
    current: Option<&str>,
    on_pick: Rc<dyn Fn(String)>,
) -> adw::Dialog {
    let spec = artwork::spec(key).expect("known artwork slot");
    let builder = crate::ui_builder("picker");
    let dialog: adw::Dialog = builder.object("picker_dialog").expect("picker dialog");
    let picker_title: adw::WindowTitle = builder.object("picker_title").expect("picker title");
    let flow: gtk::FlowBox = builder.object("picker_flow").expect("picker flow");
    let scroller: gtk::ScrolledWindow = builder.object("picker_scroller").expect("picker scroller");
    let empty: adw::StatusPage = builder.object("picker_empty").expect("picker empty");

    dialog.set_title(&slot_label(spec.key));
    picker_title.set_title(&slot_label(spec.key));
    let items = picker_items(key, catalog);
    // The picker closes together with the preview once a variant is used, so
    // the flow returns straight to the artwork cards.
    let on_use_with_close: Rc<dyn Fn(String)> = {
        let dialog = dialog.clone();
        let on_pick = on_pick.clone();
        Rc::new(move |url| {
            on_pick(url);
            dialog.close();
        })
    };
    let tiles: Rc<RefCell<Vec<gtk::Button>>> = Rc::new(RefCell::new(Vec::new()));
    if items.is_empty() {
        empty.set_title(&tr("No variants available"));
        empty.set_visible(true);
        scroller.set_visible(false);
    } else {
        #[cfg(debug_assertions)]
        crate::flow_keys::trace(&format!(
            "picker open key={key} items={} current={}",
            items.len(),
            current.is_some()
        ));
        flow.set_focusable(false);
        for (index, item) in items.iter().enumerate() {
            let button = picker_tile(item, current == Some(item.url.as_str()), key);
            tiles
                .borrow_mut()
                .push(button.clone().upcast::<gtk::Button>());
            let items_for_click = items.clone();
            let on_pick = on_use_with_close.clone();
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
            // Expand the flow box cell to the row width: with a single tile
            // in the row (the common picker case) that centers the tile
            // instead of leaving it stuck to the left edge. The cell itself
            // stays out of the focus chain so only the tile button draws the
            // focus ring.
            if let Some(flow_child) = flow.child_at_index(index as i32) {
                flow_child.set_focusable(false);
                flow_child.set_hexpand(true);
            }
        }
        crate::flow_keys::install_grid_arrow_keys(&flow, tiles.clone());
        #[cfg(debug_assertions)]
        if std::env::var_os("NONSTEAM_TEST_OPEN_PREVIEW").is_some() {
            let parent = parent.clone();
            let key = key.to_string();
            let items = items.clone();
            let on_pick = on_use_with_close.clone();
            gtk::glib::timeout_add_seconds_local_once(1, move || {
                open_preview_dialog(&parent, &key, items, 0, on_pick);
            });
        }
    }
    // Center the tiles from the first frame: the poll below only corrects
    // this estimate on window resizes, so derive the same margins upfront
    // from the host window the parent sheet lives in instead of letting
    // the tiles sit at the left edge until the first poll tick.
    if !items.is_empty() {
        let (tile_width, _, _, _) = picker_tile_size(key);
        let host_width = ui_common::dialog_host_width(parent);
        let sheet_width = ui_common::staged_sheet_width(dialog.content_width(), host_width);
        let margin = picker_center_margin(sheet_width, tile_width, items.len() as i32);
        flow.set_margin_start(margin);
        flow.set_margin_end(margin);
    }
    if let Some(root) = dialog.child() {
        crate::flow_keys::install_enter_activates_button(&root);
    }
    crate::present_dialog("artwork-picker", &dialog, parent);
    // Fit like every other dialog: the natural measure is taken at the
    // design width, so at a narrow bottom-sheet allocation the flow box
    // wraps to fewer tiles per row than measured and the sheet would keep
    // the wrong height (varying by slot, since tile sizes differ per slot).
    ui_common::fit_dialog_to_content_later(&dialog);
    // Start on the current choice (or the first tile) so arrows and Enter
    // work as soon as the picker opens.
    if !items.is_empty() {
        let focus_index = items
            .iter()
            .position(|item| current == Some(item.url.as_str()))
            .unwrap_or(0);
        let focus_tile = tiles.borrow().get(focus_index).cloned();
        if let Some(tile) = focus_tile {
            crate::flow_keys::focus_when_ready(tile.upcast(), "picker tile");
        }
    }

    // Center the tile rows horizontally: a flow box packs from the left, so
    // a single tile in a wide sheet sits at the edge with the rest of the
    // row empty. Poll the allocated sheet width and split the leftover
    // space into the flow box margins, the same width poll the slot grid
    // reflow uses, recomputed from the tile size of this slot.
    let (tile_width, _, _, _) = picker_tile_size(key);
    let tile_count = items.len() as i32;
    let flow_for_poll = flow.clone();
    let picker_closed = Rc::new(Cell::new(false));
    let picker_closed_flag = picker_closed.clone();
    dialog.connect_closed(move |_| picker_closed_flag.set(true));
    let picker_dialog_weak = dialog.downgrade();
    glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
        if picker_closed.get() {
            return glib::ControlFlow::Break;
        }
        let Some(dialog) = picker_dialog_weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        // Estimate the width the sheet is actually allocated from the host
        // window, not from the child's current allocation: once margins
        // push the flow box wider than the window, the allocation itself
        // stays wide and a poll based on it would never shrink back.
        let host_width = ui_common::dialog_host_width(&dialog);
        let sheet_width = ui_common::staged_sheet_width(dialog.content_width(), host_width);
        if sheet_width > 0 && tile_count > 0 && !ui_common::dialog_presenting(&dialog) {
            let margin = picker_center_margin(sheet_width, tile_width, tile_count);
            if flow_for_poll.margin_start() != margin {
                flow_for_poll.set_margin_start(margin);
                flow_for_poll.set_margin_end(margin);
            }
        }
        glib::ControlFlow::Continue
    });
    dialog
}

#[derive(Clone)]
struct PreviewItem {
    url: String,
    thumb: String,
    title: String,
    dimensions: String,
}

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
        });
    }
    items
}

/// Parse a catalog dimension label ("920×430") back into pixels, for the
/// items that carry one. Unknown sizes stay unknown.
fn parse_dimensions(text: &str) -> Option<(i32, i32)> {
    let (width, height) = text.split_once('×')?;
    let width = width.trim().parse::<i32>().ok()?;
    let height = height.trim().parse::<i32>().ok()?;
    if width > 0 && height > 0 {
        Some((width, height))
    } else {
        None
    }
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
    let preview_title: adw::WindowTitle = builder.object("preview_title").expect("preview title");
    let previous: gtk::Button = builder.object("previous_button").expect("previous");
    let next: gtk::Button = builder.object("next_button").expect("next");
    let zoom_out: gtk::Button = builder.object("zoom_out_button").expect("zoom out");
    let zoom_in: gtk::Button = builder.object("zoom_in_button").expect("zoom in");
    let reset: gtk::Button = builder.object("reset_zoom_button").expect("reset zoom");
    let picture: gtk::Picture = builder.object("preview_picture").expect("preview picture");
    let dimensions: gtk::Label = builder.object("dimensions_label").expect("dimensions");
    let use_button: gtk::Button = builder.object("use_button").expect("use button");

    dialog.set_title(&slot_label(key));
    preview_title.set_title(&slot_label(key));
    previous.set_tooltip_text(Some(&tr("Previous variant")));
    next.set_tooltip_text(Some(&tr("Next variant")));
    zoom_out.set_tooltip_text(Some(&tr("Zoom out")));
    zoom_in.set_tooltip_text(Some(&tr("Zoom in")));
    reset.set_tooltip_text(Some(&tr("Reset zoom")));
    use_button.set_label(&tr("Use this variant"));

    let base = Rc::new(Cell::new((960i32, 720i32)));
    // Size the stage synchronously from the catalog dimensions of the first
    // variant, before presenting: the sheet then presents at its fitting
    // height with libadwaita's stock animation alone. Starting from an
    // unsized picture made the height fit only when the texture landed,
    // and that second grow animation underneath the presentation slide is
    // what read as a stretching custom dialog animation in bottom sheets.
    let start_index = start_index.min(items.len().saturating_sub(1));
    if let Some((width, height)) = items
        .get(start_index)
        .and_then(|item| parse_dimensions(&item.dimensions))
    {
        base.set((width, height));
    }
    let (initial_width, initial_height) = base.get();
    picture.set_size_request(initial_width, initial_height);
    // Hide the header title up front when the sheet will be too narrow for
    // it next to the buttons, so the header does not reflow mid
    // presentation when the poll first runs. The poll below only tracks
    // later window resizes.
    let host_width = ui_common::dialog_host_width(parent);
    let sheet_width = ui_common::staged_sheet_width(dialog.content_width(), host_width);
    preview_title.set_visible(sheet_width >= 600);
    let zoom = Rc::new(Cell::new(1.0f64));
    let apply_zoom = {
        let picture = picture.clone();
        let base = base.clone();
        let zoom = zoom.clone();
        let dialog_for_zoom = dialog.clone();
        Rc::new(move || {
            let (width, height) = base.get();
            let factor = zoom.get();
            picture.set_size_request(
                ((width as f64) * factor).max(64.0) as i32,
                ((height as f64) * factor).max(64.0) as i32,
            );
            // The dialog height follows the image at the current zoom, so a
            // wide banner gets a short sheet and a portrait capsule a tall
            // one, instead of a fixed full-window stage with vast empty
            // letterbox space above and below a wide image.
            ui_common::fit_dialog_to_content_later(&dialog_for_zoom);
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
            let text = if item.dimensions.is_empty() {
                format!("{} · {} / {}", item.title, index + 1, len)
            } else {
                format!(
                    "{} · {} · {} / {}",
                    item.title,
                    item.dimensions,
                    index + 1,
                    len
                )
            };
            dimensions.set_text(&text);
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
    // Pin the fitting height before presenting (the picture is already
    // sized above), then present: libadwaita runs its stock presentation
    // animation on a correctly sized sheet, and the guard in the fit
    // system keeps any late correction from animating underneath it. The
    // second fit call after presenting arms the resize watcher on the
    // mapped dialog.
    if let Some(root) = dialog.child() {
        let use_for_return = use_button.clone();
        crate::flow_keys::install_return_action(
            &root,
            Rc::new(move || {
                if use_for_return.is_sensitive() {
                    use_for_return.emit_clicked();
                }
            }),
        );
    }
    ui_common::fit_dialog_to_content_later(&dialog);
    crate::present_dialog("artwork-preview", &dialog, parent);
    ui_common::fit_dialog_to_content_later(&dialog);
    // The variant is confirmed with Enter, so focus starts on its button.
    let use_for_focus = use_button.clone();
    crate::flow_keys::focus_when_ready(use_for_focus.upcast(), "preview use");

    // The header carries previous/next, both zooms and the reset ratio
    // next to the title. Below a sheet width where they no longer fit
    // beside it, the title hides (the footer dimensions line already says
    // the variant name and size) instead of ellipsizing to a stub and
    // squeezing the buttons. Polling the allocated width tracks window
    // resizes and the bottom-sheet breakout the same way the slot grid
    // reflow does.
    let preview_closed = Rc::new(Cell::new(false));
    let preview_closed_flag = preview_closed.clone();
    dialog.connect_closed(move |_| preview_closed_flag.set(true));
    let preview_title_for_poll = preview_title.clone();
    let preview_dialog_weak = dialog.downgrade();
    glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
        if preview_closed.get() {
            return glib::ControlFlow::Break;
        }
        let Some(dialog) = preview_dialog_weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let width = dialog.child().map(|child| child.width()).unwrap_or(0);
        if width > 0 && !ui_common::dialog_presenting(&dialog) {
            preview_title_for_poll.set_visible(width >= 600);
        }
        glib::ControlFlow::Continue
    });
}

fn picker_tile(item: &PreviewItem, selected: bool, key: &str) -> gtk::ToggleButton {
    // Built in code with the fixed-measure SlotWell, like slot cards: a
    // plain box well measures at the picture's texture size, which made
    // tile and row sizes (and with them the picker sheet height) depend on
    // each variant's pixel dimensions instead of the designed tile size.
    let (tile_width, tile_height, well_width, well_height) = picker_tile_size(key);
    let button = gtk::ToggleButton::new();
    button.add_css_class("card");
    button.set_size_request(tile_width, tile_height);
    // Expand to the flow box cell width: with a single tile in the row (the
    // common picker case) the cell is the whole row, and the well below is
    // centered inside it, instead of the tile sitting at the left edge
    // with the rest of the row empty.
    button.set_hexpand(true);
    // A toggle in its checked state is how Adwaita marks the current choice,
    // so the tile needs no style class of its own.
    button.set_active(selected);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    content.set_margin_top(8);
    content.set_margin_bottom(8);
    content.set_margin_start(8);
    content.set_margin_end(8);

    let well = SlotWell::new();
    well.set_size_request(well_width, well_height);
    well.set_halign(gtk::Align::Center);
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
    if key == "logo" {
        picture.add_css_class("osd");
    }
    well.set_child(&picture);
    content.append(&well);

    let title = gtk::Label::new(None);
    title.set_xalign(0.0);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_single_line_mode(true);
    title.add_css_class("caption");
    title.set_label(&item.title);
    content.append(&title);

    let dims = gtk::Label::new(None);
    dims.set_xalign(0.0);
    dims.set_ellipsize(gtk::pango::EllipsizeMode::End);
    dims.set_single_line_mode(true);
    dims.add_css_class("caption");
    dims.add_css_class("dim-label");
    dims.set_visible(!item.dimensions.is_empty());
    dims.set_label(&item.dimensions);
    content.append(&dims);

    button.set_child(Some(&content));
    load_picture(&picture, None, None, &item.thumb);
    button
}
