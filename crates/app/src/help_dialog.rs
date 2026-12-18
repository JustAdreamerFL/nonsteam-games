use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;

use crate::i18n::tr;
use crate::{UiRefs, ui_builder, ui_common};

/// The Help sheet. The blueprint declares only the empty groups, and the
/// entries are built here like the shortcut rows, so the texts stay in one
/// place next to the dialog that shows them and the extractor finds every
/// `tr()` literal. Each entry is a title with a short explanation under it,
/// because most of what needs explaining is why a button exists at all, and
/// the honest answer for Refresh library is that the app refreshes itself
/// after its own changes and the button only covers changes made elsewhere.
pub fn open_help_dialog(refs: &Rc<UiRefs>) {
    let builder = ui_builder("help");
    let dialog: adw::PreferencesDialog = builder.object("help_dialog").expect("help dialog");
    let library_group: adw::PreferencesGroup =
        builder.object("library_group").expect("library group");
    let artwork_group: adw::PreferencesGroup =
        builder.object("artwork_group").expect("artwork group");
    let steam_group: adw::PreferencesGroup = builder.object("steam_group").expect("steam group");
    let updates_group: adw::PreferencesGroup =
        builder.object("updates_group").expect("updates group");

    dialog.set_title(&tr("Help"));
    dialog.set_content_width(620);
    library_group.set_title(&tr("Library"));
    artwork_group.set_title(&tr("Artwork"));
    steam_group.set_title(&tr("Steam"));
    updates_group.set_title(&tr("Updates"));

    help_row(
        &library_group,
        &tr("Refresh library"),
        &tr(
            "Reloads the game list and its artwork. Use it after changing shortcuts in Steam itself or with another tool. Changes made here show up automatically.",
        ),
    );
    help_row(
        &library_group,
        &tr("Adding a game"),
        &tr(
            "Choose the game's executable, check the name and artwork, then press Create Shortcut. Restart Steam afterwards to see the game in your library.",
        ),
    );
    help_row(
        &library_group,
        &tr("Editing a game"),
        &tr(
            "Click a game card to edit it. You can rename it, change its artwork, reset it to Steam's official artwork or remove it. Renaming and removing are saved with Save changes; artwork is saved as soon as you pick it.",
        ),
    );

    help_row(
        &artwork_group,
        &tr("Steam match"),
        &tr(
            "Links the game to a matching Steam store page so official artwork can be downloaded. If the suggestion is wrong, use Search Steam to pick the right game. Without a match, generated artwork is used.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("Artwork slots"),
        &tr(
            "Each slot is one picture Steam shows: Portrait, Wide, Hero, Logo and Icon. Click a slot to choose another image. Steam's official image stays the default.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("SteamGridDB"),
        &tr(
            "An optional library of community artwork with many extra choices. It needs a free API key from steamgriddb.com. You can skip it and add the key later in Preferences.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("Generated artwork"),
        &tr(
            "When no real image is available, the app creates a simple cover with your game's initials. Picking a Steam match or another artwork variant replaces it.",
        ),
    );

    help_row(
        &steam_group,
        &tr("Restarting Steam"),
        &tr(
            "Steam reads shortcuts and artwork when it starts, so restart it to see a new game or new artwork. The app never restarts Steam without asking, and restarting closes any running game.",
        ),
    );
    help_row(
        &steam_group,
        &tr("Live artwork"),
        &tr(
            "An optional setting in Preferences, off by default. It updates artwork in a running Steam without restarting, but turning it on or off needs one restart. Only use it on your own computer.",
        ),
    );

    help_row(
        &updates_group,
        &tr("Updates"),
        &tr(
            "The installed version can check for and install updates. A manual check only looks for a new version; pressing Install and restart applies it. Portable, Flatpak and package manager versions are updated with their own tools instead.",
        ),
    );

    crate::present_dialog("help", dialog.upcast_ref(), &refs.window);
    ui_common::fit_dialog_to_content_later(dialog.upcast_ref());
}

/// One explanation: a bold title and a wrapped paragraph under it, as a row
/// of the group so the sheet keeps the Preferences look and scrolls as one
/// page. An ActionRow subtitle would work too, but a plain wrapped label
/// keeps the full group width for the text and reads as a paragraph.
fn help_row(group: &adw::PreferencesGroup, title: &str, body: &str) {
    let row = adw::PreferencesRow::new();
    let box_ = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(12)
        .build();

    let title_label = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .wrap(true)
        .hexpand(true)
        .build();
    title_label.add_css_class("title-4");

    let body_label = gtk::Label::builder()
        .label(body)
        .xalign(0.0)
        .wrap(true)
        .hexpand(true)
        .build();

    box_.append(&title_label);
    box_.append(&body_label);
    row.set_child(Some(&box_));
    group.add(&row);
}
