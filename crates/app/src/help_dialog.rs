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
            "Re-reads the shortcuts file (shortcuts.vdf) and the artwork files on disk, then rebuilds the grid and scrolls back to the top. You need it only after a change made outside this app, for example a shortcut added or edited in Steam itself, by another tool, or by hand. Adding, editing, renaming, removing and artwork changes made here already refresh the grid on their own, so pressing it then changes nothing except the scroll position.",
        ),
    );
    help_row(
        &library_group,
        &tr("Adding a game"),
        &tr(
            "Pick the executable, confirm the name, choose the Steam match and then the artwork. The app writes the shortcut for the active Steam user and downloads the artwork next to it. Restart Steam to see the new game in your library and in Big Picture too. Without a Steam match no official artwork is downloaded and a generated placeholder is used instead.",
        ),
    );
    help_row(
        &library_group,
        &tr("Editing a card"),
        &tr(
            "Click a card to open its edit sheet. Name changes are saved with the Save changes button in the header. Artwork picked in the variant editor is written straight away and has no Save button. Reset to official Steam artwork asks first because it replaces every slot, including artwork picked by hand. Remove from Steam deletes the shortcut and its artwork files.",
        ),
    );

    help_row(
        &artwork_group,
        &tr("Steam match"),
        &tr(
            "The match links your shortcut to a Steam store page, and the official artwork comes from that page: the portrait cover, the wide capsule, the hero banner, the logo and an icon cropped from the portrait. A wrong match means wrong artwork, so pick the right match with Change or Search Steam when the automatic suggestion misses. With no match the app falls back to generated artwork.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("Artwork slots"),
        &tr(
            "Portrait is the tall cover shown for the game, Wide is the horizontal capsule, Hero is the wide banner behind the game page, Logo is transparent artwork Steam can draw over the cover or the hero, and Icon is the small shortcut icon. Every slot can be replaced with a SteamGridDB variant, the official Steam image stays the default.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("SteamGridDB"),
        &tr(
            "An optional artwork library that needs a free API key from steamgriddb.com/profile/preferences/api. It supplies alternative variants for every slot and a fallback when Steam has no image for a slot or only a small one. Official artwork needs no key. You can skip the key at first launch and add it later in Preferences.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("Generated artwork"),
        &tr(
            "When no real image is available for a slot, the app draws a flat cover with the initials of the game name. The placeholder is marked on disk, so a later refresh, a Steam match or a reset replaces it with a real download. A cover that stays a flat colour usually means no Steam match is linked to the game.",
        ),
    );
    help_row(
        &artwork_group,
        &tr("Press and hold a card"),
        &tr(
            "Press and hold a card instead of clicking it to re-download the official Steam artwork for that game. This is the same reset as the button in the edit sheet, but it asks nothing first and it overwrites artwork picked by hand. Use the edit sheet when you chose variants yourself, because there the reset asks before it replaces them.",
        ),
    );

    help_row(
        &steam_group,
        &tr("Restarting Steam"),
        &tr(
            "Steam reads the shortcuts file and the artwork files when it starts. A new game therefore appears only after a Steam restart, and artwork changes made here show at the next Steam start as well. The app does not restart Steam by itself, except through the Restart Steam button in Preferences and in the live artwork banner, and those warn first that running games will close. Live artwork below is the exception for artwork changes on games that already exist.",
        ),
    );
    help_row(
        &steam_group,
        &tr("Live artwork"),
        &tr(
            "An optional setting in Preferences, off by default. When it is on, the app pushes artwork changes into the running Steam through its internal debug port, so no restart is needed to see them. Turning it on or off still needs a Steam restart, and adding a brand new game needs one too, because the shortcut itself is written to the file. The debug port has no password, so any program running as you can control Steam while it is open. Keep it off on a shared computer, and if live apply fails the artwork files are still written and appear after a restart.",
        ),
    );

    help_row(
        &updates_group,
        &tr("Updates"),
        &tr(
            "Only the installed copy updates itself. A check downloads only the small signed manifest, and the automatic check at startup also downloads a newer package in the background, which is applied the next time the app closes. A manual check in Preferences downloads nothing, the package downloads only after you press Install and restart, which quits the app, applies the update and starts the new version. Portable builds, Flatpak and package manager installs never update themselves, and Preferences says where the new version comes from instead.",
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
