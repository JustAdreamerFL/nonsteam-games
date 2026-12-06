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
            "applications-games-symbolic",
            true,
        );
        return;
    }

    refs.empty_page.set_visible(false);
    refs.scroller.set_visible(true);
    for game in &games {
        let card = game_card(refs, game);
        refs.flow.append(&card);
    }
}
