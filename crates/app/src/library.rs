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
/// Smallest size the grid reports: two cards side by side (the window
/// floor the grid always had, with the cards at `columns_for_width`'s
/// minimum of two at that width once decorations are added) and one row.
const MIN_WIDTH: i32 = 2 * CARD_WIDTH + GAP + 2 * PAGE_MARGIN;
const MIN_HEIGHT: i32 = CARD_HEIGHT + 2 * PAGE_MARGIN;
const ABSOLUTE_MAX_COLUMNS: usize = 12;

/// The library grid: a column of card rows, each row centered
/// horizontally, the whole stack centered vertically while it is shorter
/// than the viewport.
///
/// A plain `GtkBox` stack of rows cannot do the shrinking half of this:
/// a box measures as wide as its widest row, so the window minimum width
/// becomes the widest row and the window refuses to narrow below it
/// (measured: a 640 px request clamped at 962 px with a four-card row
/// loaded). This widget therefore measures its minimum at two cards and
/// its natural size at the widest/tallest row, and centers itself in
/// `size_allocate`, the same direct-`Widget` subclassing the artwork
/// `SlotWell` uses.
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
            gtk::Orientation::Vertical => (MIN_HEIGHT, height.max(MIN_HEIGHT), 0, 0),
            _ => (0, 0, 0, 0),
        }
    }

    fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
        self.parent_size_allocate(width, height, baseline);
        let rows: Vec<gtk::Widget> = self.rows.borrow().clone();
        let (_, natural_height) = self.natural_size();
        // Shorter than the viewport: the stack sits in the middle.
        // Taller: allocation height equals natural height and the
        // scroller owns the scrolling, so the offset is just the margin.
        let mut y = PAGE_MARGIN + ((height - natural_height) / 2).max(0);
        for row in &rows {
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
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
        let Some(grid) = grid_weak.upgrade() else {
            return gtk::glib::ControlFlow::Break;
        };
        let Some(scroller) = scroller_weak.upgrade() else {
            return gtk::glib::ControlFlow::Break;
        };
        relayout(&grid, scroller.width());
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

fn ceil_sqrt(count: usize) -> usize {
    let mut rows = (count as f64).sqrt().ceil() as usize;
    while rows > 1 && (rows - 1) * (rows - 1) >= count {
        rows -= 1;
    }
    while rows * rows < count {
        rows += 1;
    }
    rows.max(1)
}

/// Card counts per row for `count` cards in a window that fits `columns`
/// per row. Every row is centered by `LibraryGrid`, so a full row looks
/// like the old grid and a short row sits under the middle of the rows
/// above it.
///
/// When more cards exist than fit in one row, rows fill greedily and only
/// the last one is short (and therefore centered). When every card would
/// fit in a single row, the cards instead spread over a near-square stack
/// of rows, top rows one wider than the bottom where the count needs it,
/// so the pile widens upward: 3 cards become the 2+1 reverse triangle,
/// 5 become 2+2+1 and 4 become 2+2. One or two cards stay a single
/// centered row, because a 1+1 column or a spread-out pair at the edges
/// would read worse than the row.
fn row_sizes(count: usize, columns: usize) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    let columns = columns.max(1);
    if count > columns {
        let mut sizes = Vec::new();
        let mut remaining = count;
        while remaining > columns {
            sizes.push(columns);
            remaining -= columns;
        }
        sizes.push(remaining);
        return sizes;
    }
    if count <= 2 {
        return vec![count];
    }
    let rows = ceil_sqrt(count);
    let base = count / rows;
    let extra = count % rows;
    (0..rows)
        .map(|row| base + usize::from(row < extra))
        .collect()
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
    fn row_sizes_stack_a_few_cards_into_a_reversed_pile() {
        assert_eq!(row_sizes(1, 4), vec![1]);
        assert_eq!(row_sizes(2, 4), vec![2]);
        assert_eq!(row_sizes(3, 4), vec![2, 1]);
        assert_eq!(row_sizes(4, 4), vec![2, 2]);
        assert_eq!(row_sizes(5, 6), vec![2, 2, 1]);
        assert_eq!(row_sizes(6, 8), vec![2, 2, 2]);
        assert_eq!(row_sizes(7, 8), vec![3, 2, 2]);
        assert_eq!(row_sizes(10, 12), vec![3, 3, 2, 2]);
    }
}
