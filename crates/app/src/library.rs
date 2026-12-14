use gtk::prelude::*;
use nonsteam_core::{paths, steam};
use std::rc::Rc;

use crate::i18n::tr;
use crate::{UiRefs, game_card};

pub fn refresh(refs: &Rc<UiRefs>) {
    while let Some(child) = refs.flow.first_child() {
        refs.flow.remove(&child);
    }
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
    let (min_per_line, max_per_line) = grid_bounds(games.len());
    refs.flow.set_min_children_per_line(min_per_line);
    refs.flow.set_max_children_per_line(max_per_line);
    for game in &games {
        let card = game_card(refs, game);
        refs.flow.append(&card);
        crate::grid_keys::relax_cell(&card);
    }
}

/// Column bounds for the library grid, as (min, max) children per line.
///
/// The max is capped at the item count (and at the absolute 12 from the
/// blueprint). Without the cap GtkFlowBox keeps adding columns as the
/// window widens past the point where every item fits in a single row,
/// and the homogeneous box spreads those empty cells too, so the cards
/// cluster on the left with a dead strip on the right instead of the
/// whitespace between them growing. The cap is only a ceiling and holds
/// no state, so shrinking the window still drops back through the normal
/// breakpoints to fewer columns and more rows.
///
/// A single item also lowers the min to 1, because the blueprint min of 2
/// must never exceed the max.
fn grid_bounds(count: usize) -> (u32, u32) {
    const ABSOLUTE_MAX: u32 = 12;
    if count == 0 {
        return (2, ABSOLUTE_MAX);
    }
    let max = u32::try_from(count).unwrap_or(u32::MAX).min(ABSOLUTE_MAX);
    (2.min(max), max)
}

#[cfg(test)]
mod tests {
    use super::grid_bounds;

    #[test]
    fn grid_bounds_caps_columns_at_item_count() {
        assert_eq!(grid_bounds(0), (2, 12));
        assert_eq!(grid_bounds(1), (1, 1));
        assert_eq!(grid_bounds(2), (2, 2));
        assert_eq!(grid_bounds(5), (2, 5));
        assert_eq!(grid_bounds(12), (2, 12));
        assert_eq!(grid_bounds(30), (2, 12));
    }
}
