//! Keyboard navigation for the library grid.
//!
//! Adwaita paints two different focus rings inside a FlowBox: one around the
//! whole cell (`flowbox > flowboxchild:focus:focus-visible` in its stylesheet)
//! and the stock `button.card` ring around the card. A cell is wider than a
//! centred card, so the two rings never line up and moving with the arrow keys
//! swapped one for the other. Only the button ring is wanted, so the cells and
//! the FlowBox itself stop taking focus and the keys move real focus between
//! the card buttons instead.

use gtk::prelude::*;
use gtk::{gdk, glib};
use std::rc::Rc;

use crate::UiRefs;

/// A cell in grid coordinates, as (x, y, width, height).
pub(crate) type Cell = (f64, f64, f64, f64);

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    /// The score a candidate gets when it lies in this direction from `delta`,
    /// or `None` when it is not in that direction at all. Movement along the
    /// axis of the arrow counts once, drift across it counts three times, so
    /// the neighbour in the same row (or column) always wins.
    fn score(self, dx: f64, dy: f64) -> Option<f64> {
        match self {
            Direction::Left if dx < -1.0 => Some(-dx + 3.0 * dy.abs()),
            Direction::Right if dx > 1.0 => Some(dx + 3.0 * dy.abs()),
            Direction::Up if dy < -1.0 => Some(-dy + 3.0 * dx.abs()),
            Direction::Down if dy > 1.0 => Some(dy + 3.0 * dx.abs()),
            _ => None,
        }
    }
}

/// Index of the cell the arrow key should move focus to.
pub(crate) fn neighbour(cells: &[Cell], current: usize, direction: Direction) -> Option<usize> {
    let (cx, cy, cw, ch) = *cells.get(current)?;
    let (cx, cy) = (cx + cw / 2.0, cy + ch / 2.0);
    let mut best: Option<(f64, usize)> = None;
    for (index, cell) in cells.iter().enumerate() {
        if index == current {
            continue;
        }
        let (x, y, w, h) = *cell;
        let Some(score) = direction.score(x + w / 2.0 - cx, y + h / 2.0 - cy) else {
            continue;
        };
        if best.is_none_or(|(best_score, _)| score < best_score) {
            best = Some((score, index));
        }
    }
    best.map(|(_, index)| index)
}

/// Card buttons in grid order, one per FlowBox cell.
fn cards(flow: &gtk::FlowBox) -> Vec<gtk::Button> {
    let mut cards = Vec::new();
    let mut child = flow.first_child();
    while let Some(widget) = child {
        if let Some(card) = widget
            .clone()
            .downcast::<gtk::FlowBoxChild>()
            .ok()
            .and_then(|cell| cell.child())
            .and_then(|inner| inner.downcast::<gtk::Button>().ok())
        {
            cards.push(card);
        }
        child = widget.next_sibling();
    }
    cards
}

/// Where each card sits, in FlowBox coordinates.
fn cells(flow: &gtk::FlowBox, cards: &[gtk::Button]) -> Vec<Cell> {
    cards
        .iter()
        .map(|card| match card.compute_bounds(flow) {
            Some(rect) => (
                f64::from(rect.x()),
                f64::from(rect.y()),
                f64::from(rect.width()),
                f64::from(rect.height()),
            ),
            None => (0.0, 0.0, 0.0, 0.0),
        })
        .collect()
}

/// Hand the grid's arrow keys to the card buttons and keep the FlowBox cells
/// out of the focus chain, so only the card's own Adwaita ring is ever drawn.
pub(crate) fn install(refs: &Rc<UiRefs>) {
    refs.flow.set_focusable(false);
    let keys = gtk::EventControllerKey::new();
    let flow = refs.flow.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        if state.intersects(gtk::accelerator_get_default_mod_mask()) {
            return glib::Propagation::Proceed;
        }
        let cards = cards(&flow);
        let Some(current) = cards.iter().position(|card| card.is_focus()) else {
            return glib::Propagation::Proceed;
        };
        let direction = match key {
            gdk::Key::Left => Direction::Left,
            gdk::Key::Right => Direction::Right,
            gdk::Key::Up => Direction::Up,
            gdk::Key::Down => Direction::Down,
            _ => {
                if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) {
                    cards[current].activate();
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }
        };
        let cells = cells(&flow, &cards);
        if let Some(target) = neighbour(&cells, current, direction) {
            cards[target].grab_focus();
        }
        glib::Propagation::Stop
    });
    refs.flow.add_controller(keys);
}

/// Keep a fresh cell out of the focus chain. Called for every card the library
/// appends, because a refresh builds new cells each time.
pub(crate) fn relax_cell(card: &gtk::Widget) {
    if let Some(cell) = card
        .parent()
        .and_then(|p| p.downcast::<gtk::FlowBoxChild>().ok())
    {
        cell.set_focusable(false);
    }
}

#[cfg(test)]
mod tests {
    use super::{Cell, Direction, neighbour};

    /// Two columns, five cards: 1 2 / 3 4 / 5.
    fn two_columns() -> Vec<Cell> {
        let mut cells = Vec::new();
        for (row, count) in [(0, 2), (1, 2), (2, 1)] {
            for column in 0..count {
                cells.push((column as f64 * 232.0, row as f64 * 342.0, 220.0, 330.0));
            }
        }
        cells
    }

    /// Four columns on the first row, one card below: 1 2 3 4 / 5.
    fn four_columns() -> Vec<Cell> {
        let mut cells: Vec<Cell> = (0..4)
            .map(|column| (column as f64 * 232.0, 0.0, 220.0, 330.0))
            .collect();
        cells.push((0.0, 342.0, 220.0, 330.0));
        cells
    }

    #[test]
    fn arrows_walk_the_real_grid() {
        let cells = two_columns();
        assert_eq!(neighbour(&cells, 0, Direction::Right), Some(1));
        assert_eq!(neighbour(&cells, 0, Direction::Down), Some(2));
        assert_eq!(neighbour(&cells, 1, Direction::Down), Some(3));
        assert_eq!(neighbour(&cells, 2, Direction::Right), Some(3));
        assert_eq!(neighbour(&cells, 2, Direction::Up), Some(0));
        assert_eq!(neighbour(&cells, 3, Direction::Up), Some(1));
        assert_eq!(neighbour(&cells, 0, Direction::Left), None);
        assert_eq!(neighbour(&cells, 0, Direction::Up), None);
    }

    #[test]
    fn a_wide_last_row_does_not_pull_the_wrong_neighbour_down() {
        let cells = four_columns();
        assert_eq!(neighbour(&cells, 1, Direction::Down), Some(4));
        assert_eq!(neighbour(&cells, 4, Direction::Up), Some(0));
        assert_eq!(neighbour(&cells, 0, Direction::Down), Some(4));
        assert_eq!(neighbour(&cells, 3, Direction::Left), Some(2));
    }

    #[test]
    fn a_single_card_has_nowhere_to_go() {
        let cells = vec![(0.0, 0.0, 220.0, 330.0)];
        for direction in [
            Direction::Left,
            Direction::Right,
            Direction::Up,
            Direction::Down,
        ] {
            assert_eq!(neighbour(&cells, 0, direction), None);
        }
    }
}
