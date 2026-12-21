use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use libadwaita as adw;
use nonsteam_core::{paths, steam};
use std::cell::RefCell;
use std::rc::Rc;

use crate::i18n::tr;
use crate::{UiRefs, game_card};

/// Card size from `card.blp` (`width-request`/`height-request` there). The
/// layout math below has to agree with the blueprint, because the rows are
/// built in code now.
const CARD_WIDTH: i32 = 220;
const CARD_HEIGHT: i32 = 330;
/// Gap between cards: horizontal spacing on the row boxes and the
/// vertical pitch between rows in `LibraryGrid::size_allocate`.
const GAP: i32 = 12;
/// Page margin around the rows, inside the grid widget's own size.
const PAGE_MARGIN: i32 = 18;
/// Half of the title bar height. The grid is centred inside the scroller
/// below the header bar, so measured against the whole window the blank area
/// above a short stack reads larger than the one below. Pull the centred
/// stack up by up to this much while there is slack, making the visual top
/// and bottom whitespace equal.
const HEADER_BALANCE: i32 = 24;
/// Smallest size the grid reports horizontally: two cards side by side (the
/// window floor the grid always had, with the cards at
/// `columns_for_width`'s minimum of two at that width once decorations are
/// added). Vertically the reported minimum is the full stack instead: a
/// `GtkScrolledWindow` only overflows (and scrolls) when the child's minimum
/// exceeds the viewport, so a one-row minimum clipped every row below the
/// fold with no scrollbar. The window floor stays at one row because the
/// library scroller caps it with `min-content-height`.
const MIN_WIDTH: i32 = 2 * CARD_WIDTH + GAP + 2 * PAGE_MARGIN;
pub(crate) const MIN_HEIGHT: i32 = CARD_HEIGHT + 2 * PAGE_MARGIN;
const ABSOLUTE_MAX_COLUMNS: usize = 12;

/// The library grid: a column of card rows, each row centered
/// horizontally, the whole stack centered vertically while it is shorter
/// than the viewport.
///
/// A plain `GtkBox` stack of rows cannot do the shrinking half of this:
/// a box measures as wide as its widest row, so the window minimum width
/// becomes the widest row and the window refuses to narrow below it
/// (measured: a 640 px request clamped at 962 px with a four-card row
/// loaded). This widget therefore measures its minimum width at two cards
/// and its natural size at the widest/tallest row, and centers itself in
/// `size_allocate`, the same direct-`Widget` subclassing the artwork
/// `SlotWell` uses. Vertically its minimum is the whole stack, which is
/// what makes the scroller overflow instead of clipping the rows below
/// the fold; the scroller's `min-content-height` keeps the window itself
/// shrinkable to one row.
#[derive(Default)]
pub struct LibraryGridImp {
    rows: RefCell<Vec<gtk::Widget>>,
}

#[glib::object_subclass]
impl ObjectSubclass for LibraryGridImp {
    const NAME: &'static str = "NsgLibraryGrid";
    type Type = LibraryGrid;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for LibraryGridImp {
    fn dispose(&self) {
        for row in self.rows.borrow_mut().drain(..) {
            row.unparent();
        }
    }
}

impl WidgetImpl for LibraryGridImp {
    fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
        let (width, height) = self.natural_size();
        match orientation {
            gtk::Orientation::Horizontal => (MIN_WIDTH, width.max(MIN_WIDTH), 0, 0),
            // The full stack, minimum and natural alike: this is what makes
            // the scroller overflow and scroll once the rows pass the fold.
            // The window stays shrinkable to one row through the scroller's
            // `min-content-height` cap.
            gtk::Orientation::Vertical => {
                let height = height.max(MIN_HEIGHT);
                (height, height, 0, 0)
            }
            _ => (0, 0, 0, 0),
        }
    }

    fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
        self.parent_size_allocate(width, height, baseline);
        let rows: Vec<gtk::Widget> = self.rows.borrow().clone();
        let (_, natural_height) = self.natural_size();
        // Shorter than the viewport: the stack sits in the middle, shifted
        // up by up to half the header bar so the blank space measured from
        // the window edges is balanced. Taller: allocation height equals
        // natural height and the scroller owns the scrolling, so the offset
        // is just the margin.
        let slack = ((height - natural_height) / 2).max(0);
        let mut y = PAGE_MARGIN + slack - slack.min(HEADER_BALANCE);
        for row in &rows {
            if let Ok(row_box) = row.clone().downcast::<gtk::Box>() {
                let mut count = 0;
                let mut child = row.first_child();
                while let Some(card) = child {
                    count += 1;
                    child = card.next_sibling();
                }
                if count > 1 {
                    // Space-evenly distribution: the gap between cards is
                    // never wider than the margin to the screen edges, which
                    // is what CSS space-around would give (twice the edge
                    // margin between cards). The n+1 equal gaps come out when
                    // the centred row leaves half a gap at each edge.
                    let spacing = ((width - count * CARD_WIDTH) / (count + 1)).max(GAP);
                    if row_box.spacing() != spacing {
                        row_box.set_spacing(spacing);
                    }
                }
            }
            let row_width = row.measure(gtk::Orientation::Horizontal, -1).1;
            let row_height = row.measure(gtk::Orientation::Vertical, -1).1;
            let x = ((width - row_width) / 2).max(0);
            row.size_allocate(
                &gtk::Allocation::new(x, y, row_width.max(0), row_height.max(0)),
                -1,
            );
            y += row_height + GAP;
        }
    }
}

impl LibraryGridImp {
    fn natural_size(&self) -> (i32, i32) {
        let rows = self.rows.borrow();
        if rows.is_empty() {
            return (MIN_WIDTH, MIN_HEIGHT);
        }
        let mut width = 0;
        let mut height = 0;
        for row in rows.iter() {
            width = width.max(row.measure(gtk::Orientation::Horizontal, -1).1);
            height += row.measure(gtk::Orientation::Vertical, -1).1;
        }
        height += GAP * (rows.len() as i32 - 1);
        (width + 2 * PAGE_MARGIN, height + 2 * PAGE_MARGIN)
    }
}

glib::wrapper! {
    pub struct LibraryGrid(ObjectSubclass<LibraryGridImp>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl LibraryGrid {
    pub fn new() -> Self {
        let grid: Self = glib::Object::new();
        // The old FlowBox carried the stock window background; the grid
        // is the scroller's whole content, so it paints it instead.
        grid.add_css_class("background");
        grid
    }

    pub fn clear_rows(&self) {
        for row in self.imp().rows.borrow_mut().drain(..) {
            row.unparent();
        }
        self.queue_resize();
    }

    pub fn add_row(&self, row: &gtk::Widget) {
        row.set_parent(self);
        self.imp().rows.borrow_mut().push(row.clone());
        self.queue_resize();
    }
}

pub fn refresh(refs: &Rc<UiRefs>) {
    refs.library_grid.clear_rows();
    refs.scroller.vadjustment().set_value(0.0);

    let show_status = |title: &str, description: Option<&str>, icon: &str, can_add: bool| {
        refs.empty_page.set_title(title);
        refs.empty_page.set_description(description);
        refs.empty_page.set_icon_name(Some(icon));
        refs.empty_button.set_visible(can_add);
        refs.empty_page.set_visible(true);
        refs.scroller.set_visible(false);
    };

    let Some(root) = paths::steam_root() else {
        show_status(
            &tr("Steam installation not found"),
            None,
            "dialog-warning-symbolic",
            false,
        );
        return;
    };

    let games = steam::list_games(&root, None).unwrap_or_default();
    if games.is_empty() {
        show_status(
            &tr("No non-Steam games"),
            Some(&tr("Use the + button to add a game to your Steam library.")),
            crate::APP_ICON_MARK,
            true,
        );
        return;
    }

    refs.empty_page.set_visible(false);
    refs.scroller.set_visible(true);
    let cards: Vec<gtk::Widget> = games.iter().map(|game| game_card(refs, game)).collect();
    let available = content_width(&refs.scroller, &refs.window);
    rebuild_rows(
        &refs.library_grid,
        &cards,
        &row_sizes(cards.len(), columns_for_width(available)),
    );
}

/// Re-chunk the cards into rows whenever the allocated width crosses a
/// column breakpoint. GTK4 has no allocation signal, so the width is
/// polled at the 120 ms cadence the slot grid reflow uses. Rebuilding
/// only happens when the row sizes actually change, so a poll that finds
/// the same layout does nothing and cannot loop.
///
/// The deciding width is the scroller's, not the grid's own allocation:
/// while a wide layout is loaded the grid keeps its wide natural
/// allocation after the window narrows (the scroller hands it the
/// natural width and clips), so a poll based on the grid would never
/// shrink back. The scroller always tracks the window.
pub(crate) fn install_reflow(refs: &Rc<UiRefs>) {
    let grid_weak = refs.library_grid.downgrade();
    let scroller_weak = refs.scroller.downgrade();
    let pending = Rc::new(std::cell::Cell::new(false));
    let schedule: Rc<dyn Fn()> = {
        let pending = pending.clone();
        let grid_weak = grid_weak.clone();
        let scroller_weak = scroller_weak.clone();
        Rc::new(move || {
            if pending.replace(true) {
                return;
            }
            let pending_done = pending.clone();
            let grid_weak = grid_weak.clone();
            let scroller_weak = scroller_weak.clone();
            // Run after the layout pass that reported the new width, so the
            // scroller already knows its allocation.
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(1), move || {
                pending_done.set(false);
                let (Some(grid), Some(scroller)) = (grid_weak.upgrade(), scroller_weak.upgrade())
                else {
                    return;
                };
                relayout(&grid, scroller.width());
            });
        })
    };
    // Follow the surface layout signal instead of waiting for the old 120 ms
    // poll: dragging the window edge now re-chunks the cards on the frame the
    // width crosses a column breakpoint, with the timer kept only as a
    // fallback for backends that report layout late.
    let attached = Rc::new(std::cell::Cell::new(false));
    let attach = {
        let attached = attached.clone();
        let schedule = schedule.clone();
        move |window: &adw::ApplicationWindow| {
            if attached.get() {
                return;
            }
            let Some(surface) = window.surface() else {
                return;
            };
            attached.set(true);
            let schedule = schedule.clone();
            let last_width = Rc::new(std::cell::Cell::new(surface.width()));
            surface.connect_layout(move |_, width, _| {
                if last_width.replace(width) != width {
                    schedule();
                }
            });
        }
    };
    refs.window.connect_realize({
        let attach = attach.clone();
        move |window| attach(window)
    });
    refs.window.connect_map({
        let attach = attach.clone();
        move |window| attach(window)
    });
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
        schedule();
        gtk::glib::ControlFlow::Continue
    });
}

fn relayout(grid: &LibraryGrid, viewport_width: i32) {
    let cards = collect_cards(grid);
    if cards.is_empty() {
        return;
    }
    let available = viewport_width - 2 * PAGE_MARGIN;
    if available <= 0 {
        return;
    }
    let sizes = row_sizes(cards.len(), columns_for_width(available));
    if sizes != current_row_sizes(grid) {
        rebuild_rows(grid, &cards, &sizes);
    }
}

/// Width the rows can use, before the first allocation says the real one.
/// The window starts unallocated, so fall back to the window width and
/// finally to the blueprint default width; the reflow poll corrects the
/// estimate on its first tick that disagrees.
fn content_width(scroller: &gtk::ScrolledWindow, window: &adw::ApplicationWindow) -> i32 {
    let width = if scroller.width() > 0 {
        scroller.width()
    } else if window.width() > 0 {
        window.width()
    } else {
        1000
    };
    width - 2 * PAGE_MARGIN
}

/// How many cards fit in one row at the given content width.
fn columns_for_width(available_width: i32) -> usize {
    if available_width < CARD_WIDTH {
        return 1;
    }
    (((available_width + GAP) / (CARD_WIDTH + GAP)) as usize).clamp(1, ABSOLUTE_MAX_COLUMNS)
}

/// Card counts per row for `count` cards in a window that fits `columns`
/// per row. Rows fill greedily from the top and only the last one can be
/// short; `LibraryGrid` centers every row, so a short last row sits under
/// the middle of the rows above it. A handful of cards that would fit in
/// one row stays in that one row: spreading them over a near-square stack
/// only made the grid taller than the window for no benefit.
fn row_sizes(count: usize, columns: usize) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    let columns = columns.max(1);
    let mut sizes = Vec::new();
    let mut remaining = count;
    while remaining > columns {
        sizes.push(columns);
        remaining -= columns;
    }
    sizes.push(remaining);
    sizes
}

/// The cards currently in the grid, in reading order.
fn collect_cards(grid: &LibraryGrid) -> Vec<gtk::Widget> {
    let mut cards = Vec::new();
    let mut row = grid.first_child();
    while let Some(row_widget) = row {
        let mut card = row_widget.first_child();
        while let Some(card_widget) = card {
            cards.push(card_widget.clone());
            card = card_widget.next_sibling();
        }
        row = row_widget.next_sibling();
    }
    cards
}

fn current_row_sizes(grid: &LibraryGrid) -> Vec<usize> {
    let mut sizes = Vec::new();
    let mut row = grid.first_child();
    while let Some(row_widget) = row {
        let mut count = 0;
        let mut card = row_widget.first_child();
        while let Some(card_widget) = card {
            count += 1;
            card = card_widget.next_sibling();
        }
        sizes.push(count);
        row = row_widget.next_sibling();
    }
    sizes
}

/// Lay `cards` out in rows of the given sizes (the grid centers each
/// row). A focused card keeps its focus across the rebuild, because the
/// resize poll must not steal keyboard navigation while the window is
/// being dragged.
fn rebuild_rows(grid: &LibraryGrid, cards: &[gtk::Widget], sizes: &[usize]) {
    let focused = cards.iter().position(|card| card.is_focus());
    grid.clear_rows();
    let mut remaining = cards.iter();
    for size in sizes {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, GAP);
        for _ in 0..*size {
            let Some(card) = remaining.next() else {
                break;
            };
            card.unparent();
            row.append(card);
        }
        grid.add_row(row.upcast_ref());
    }
    if let Some(index) = focused {
        cards[index].grab_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::{columns_for_width, row_sizes};

    #[test]
    fn columns_follow_the_available_width() {
        assert_eq!(columns_for_width(-10), 1);
        assert_eq!(columns_for_width(0), 1);
        assert_eq!(columns_for_width(219), 1);
        assert_eq!(columns_for_width(220), 1);
        assert_eq!(columns_for_width(451), 1);
        assert_eq!(columns_for_width(452), 2);
        assert_eq!(columns_for_width(964), 4);
        assert_eq!(columns_for_width(5000), 12);
    }

    #[test]
    fn row_sizes_fill_full_rows_and_center_the_short_tail() {
        assert_eq!(row_sizes(0, 4), Vec::<usize>::new());
        assert_eq!(row_sizes(5, 4), vec![4, 1]);
        assert_eq!(row_sizes(9, 4), vec![4, 4, 1]);
        assert_eq!(row_sizes(8, 4), vec![4, 4]);
        assert_eq!(row_sizes(5, 2), vec![2, 2, 1]);
    }

    #[test]
    fn row_sizes_keep_a_fitting_handful_in_one_row() {
        assert_eq!(row_sizes(1, 4), vec![1]);
        assert_eq!(row_sizes(2, 4), vec![2]);
        assert_eq!(row_sizes(3, 4), vec![3]);
        assert_eq!(row_sizes(4, 4), vec![4]);
        assert_eq!(row_sizes(5, 6), vec![5]);
        assert_eq!(row_sizes(6, 8), vec![6]);
        assert_eq!(row_sizes(7, 8), vec![7]);
        assert_eq!(row_sizes(10, 12), vec![10]);
    }
}
