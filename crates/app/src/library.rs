use gtk::prelude::*;
use libadwaita as adw;
use nonsteam_core::{paths, steam};
use std::rc::Rc;

use crate::i18n::{tr, tr_args};
use crate::{game_card, count_subtitle, UiRefs};

pub fn refresh(refs: &Rc<UiRefs>) {
    while let Some(child) = refs.grid.first_child() {
        refs.grid.remove(&child);
    }
    let Some(root) = paths::steam_root() else {
        refs.title.set_subtitle("");
        let status = adw::StatusPage::builder()
            .title(tr("Steam installation not found"))
            .icon_name("dialog-warning-symbolic")
            .build();
        refs.grid.attach(&status, 0, 0, 4, 1);
        return;
    };
    let games = steam::list_games(&root, None).unwrap_or_default();
    refs.title.set_subtitle(&count_subtitle(games.len()));
    if games.is_empty() {
        let status = adw::StatusPage::builder()
            .title(tr("No non-Steam games"))
            .description(tr("Use the + button to add a game to your Steam library."))
            .icon_name("applications-games-symbolic")
            .build();
        let add = gtk::Button::with_label(&tr("Add Game…"));
        add.add_css_class("suggested-action");
        add.add_css_class("pill");
        add.set_halign(gtk::Align::Center);
        add.connect_clicked({
            let refs = refs.clone();
            move |_| crate::add_dialog::open_add_dialog(&refs)
        });
        status.set_child(Some(&add));
        status.set_hexpand(true);
        status.set_vexpand(true);
        refs.grid.attach(&status, 0, 0, 4, 1);
        return;
    }
    for (index, game) in games.iter().enumerate() {
        let card = game_card(refs, game);
        refs.grid
            .attach(&card, (index % 4) as i32, (index / 4) as i32, 1, 1);
    }
    let _ = tr_args("", &[]);
}
