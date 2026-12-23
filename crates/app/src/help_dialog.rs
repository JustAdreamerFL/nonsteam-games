use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;

use crate::i18n::tr;
use crate::{UiRefs, ui_builder, ui_common, update};

/// The Help sheet. The blueprint declares only the empty groups, and the
/// entries are built here so the texts stay next to the dialog that shows
/// them and the extractor finds every `tr()` literal. Each entry says what a
/// user cannot guess from the button alone: what is saved when, what needs a
/// Steam restart, and what the updater does to the disk. Update details depend
/// on how this build is installed, so Windows installs never mention Flatpak.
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
        &tr("Adding a game"),
        &tr(
            "Drop the game's .exe on the window or pick it with Choose…. The app suggests a name and a Steam match. Fix them before Continue. Create Shortcut writes the shortcut and artwork. Restart Steam afterwards to see it.",
        ),
    );
    help_row(
        &library_group,
        &tr("Editing a game"),
        &tr(
            "Click a card to rename the game, choose another executable or change artwork. Name and executable are saved with Save changes. Each artwork pick is saved when you confirm it. Reset replaces artwork with Steam's official images. Remove deletes the shortcut and its artwork.",
        ),
    );
    help_row(
        &library_group,
        &tr("Refresh library"),
        &tr(
            "Only needed after shortcuts are changed in Steam or by another tool. The app refreshes itself after its own changes.",
        ),
    );
    help_row(
        &library_group,
        &tr("Importing games from disk"),
        &tr(
            "The menu entry Import games from disk scans this computer for games installed outside Steam and adds the ones you pick to your Steam library. Steam must be closed while it writes the shortcuts. Close Steam, run the scan, review the list and press Import.",
        ),
    );

    help_row(
        &artwork_group,
        &tr("Variants"),
        &tr(
            "Click an artwork slot to see every variant. A tile opens a full-size preview. Use this variant applies the previewed picture, Back or Escape leaves the current one. Changes are written straight away. Restarting Steam shows most of them.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("Steam match"),
        &tr(
            "The match picks the Steam store page used for official artwork. If the suggestion is wrong, use Search Steam. The artwork follows the new match.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("SteamGridDB"),
        &tr(
            "Optional community artwork source with many more variants. It needs a free API key from steamgriddb.com. The key is added in Preferences and can be skipped.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("Generated artwork"),
        &tr("Used for slots with no real image: a simple cover with the game's initials."),
    );

    help_row(
        &steam_group,
        &tr("Restarting Steam"),
        &tr(
            "Steam reads shortcuts and most artwork only when it starts. A new shortcut, name or icon needs a Steam restart. The app never restarts Steam for you, so a running game is never closed.",
        ),
    );
    help_row(
        &steam_group,
        &tr("Live artwork"),
        &tr(
            "Optional, off by default. It applies most artwork to a running Steam without a restart. If Steam is already open when you change this setting, Steam needs one restart for it to take effect. Only works on your own computer.",
        ),
    );

    let updates_body = match update::availability() {
        update::Availability::Ready { .. } => tr(
            "Auto update (on by default) checks once at every app start. When a newer version exists it is downloaded in the background and applied the next time you quit or restart the app. The old version files are deleted after the switch, so updates do not pile up on disk. Check now only looks for a version. Install and restart applies it.",
        ),
        update::Availability::Unsupported(update::Unsupported::Flatpak) => tr(
            "Flatpak builds are updated by your software manager or with flatpak update. The app cannot replace itself there.",
        ),
        update::Availability::Unsupported(update::Unsupported::PackageManager) => {
            tr("Install updates with your package manager. The app cannot replace itself there.")
        }
        update::Availability::Unsupported(update::Unsupported::Portable) => tr(
            "This portable build is updated by replacing its files with the newer release. It does not update itself.",
        ),
        update::Availability::Unsupported(update::Unsupported::MissingConfig) => tr(
            "This installation is missing its update configuration, so it cannot update itself. Reinstall it with the official installer.",
        ),
    };
    help_row(&updates_group, &tr("Updates"), &updates_body);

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
