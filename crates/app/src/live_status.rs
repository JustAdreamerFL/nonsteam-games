//! How the CEF live-artwork setting is doing, in one place.
//!
//! Two surfaces show the same state: the tinted expander row that is the whole
//! Live artwork item in Preferences, and the banner above the library. The
//! banner is the loud one: it appears only when the user has to act, so a dead
//! debug port cannot hide in a corner of a dialog, but it is the stock
//! `Adw.Banner`, so the message carries the meaning instead of the colour.

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{live_artwork, paths};
use std::rc::Rc;
use std::time::Duration;

use crate::UiRefs;
use crate::i18n::tr;
use crate::ui_common;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CefState {
    /// The opt-in setting is off; live apply is not used at all.
    Off,
    /// Enabled and Steam's debug port answers.
    Active,
    /// Enabled, Steam is running, but the port is closed.
    NeedsRestart,
    /// Enabled, Steam is not running; live apply starts with Steam.
    SteamStopped,
    /// Enabled and something answers on the port, but it is not Steam's CEF.
    PortBusy,
}

/// Blocking probe: HTTP call plus a TCP connect, so call it from
/// [`crate::ui_common::run_async`], never on the GTK main loop.
pub fn detect() -> CefState {
    // When live apply is off the state is Off no matter what the port does,
    // so the HTTP probe is skipped entirely. Probing anyway made the
    // off state arrive up to a second late, after the preferences sheet
    // had already settled at the placeholder height.
    if !live_artwork::enabled() {
        return CefState::Off;
    }
    classify(
        true,
        live_artwork::probe(),
        live_artwork::port_listening(),
        paths::steam_running(),
    )
}

/// The decision table on its own, so the ordering is testable without a
/// Steam install: a foreign listener outranks "Steam needs a restart" because
/// restarting Steam would not clear it.
fn classify(enabled: bool, probe_ok: bool, port_listening: bool, steam_running: bool) -> CefState {
    if !enabled {
        return CefState::Off;
    }
    if probe_ok {
        return CefState::Active;
    }
    if port_listening {
        return CefState::PortBusy;
    }
    if steam_running {
        CefState::NeedsRestart
    } else {
        CefState::SteamStopped
    }
}

fn row_title(state: CefState) -> String {
    match state {
        CefState::Off => tr("Live artwork is off"),
        CefState::Active => tr("Live artwork is active"),
        CefState::NeedsRestart => tr("Live artwork needs a Steam restart"),
        CefState::SteamStopped => tr("Live artwork is waiting for Steam"),
        CefState::PortBusy => tr("Another program is using Steam's debug port"),
    }
}

fn row_subtitle(state: CefState) -> String {
    match state {
        CefState::Off => tr(
            "Artwork is applied the next time Steam starts. Turn this on to see changes immediately.",
        ),
        CefState::Active => {
            tr("Steam's debug port is answering, so artwork changes appear without a restart.")
        }
        CefState::NeedsRestart => tr(
            "Steam is running without its debug port. Restart Steam to start applying artwork live.",
        ),
        CefState::SteamStopped => {
            tr("Steam is not running. Live apply starts working as soon as Steam opens.")
        }
        CefState::PortBusy => tr(
            "Something answers on port 8080 but it is not Steam. Close it and restart Steam; until then artwork applies after a restart.",
        ),
    }
}

fn icon_name(state: CefState) -> &'static str {
    // emblem-ok-symbolic is gone from the Adwaita icon theme, so the active
    // state uses the check mark the app already relies on elsewhere.
    match state {
        CefState::Off => "dialog-information-symbolic",
        CefState::Active => "object-select-symbolic",
        CefState::NeedsRestart => "software-update-available-symbolic",
        CefState::SteamStopped => "media-playback-pause-symbolic",
        CefState::PortBusy => "dialog-warning-symbolic",
    }
}

/// App colour classes that colour only the expander's header row, never
/// the nested warning rows or the switch inside it (the generic Adwaita
/// `.warning` class would cascade into every child row). Off has no tone.
const TONES: [&str; 3] = ["nsg-tone-success", "nsg-tone-warning", "nsg-tone-error"];

fn tone(state: CefState) -> Option<&'static str> {
    match state {
        CefState::Off => None,
        CefState::Active => Some("nsg-tone-success"),
        CefState::NeedsRestart | CefState::SteamStopped => Some("nsg-tone-warning"),
        CefState::PortBusy => Some("nsg-tone-error"),
    }
}

fn retint(widget: &impl IsA<gtk::Widget>, wanted: Option<&str>) {
    for class in TONES {
        widget.remove_css_class(class);
    }
    if let Some(wanted) = wanted {
        widget.add_css_class(wanted);
    }
}

/// The tinted status header of the preferences expander, which is itself the
/// single Live artwork item: its title carries the state and expanding it
/// shows the warnings and the switch.
#[derive(Clone)]
pub struct StatusRow {
    row: adw::ExpanderRow,
    icon: gtk::Image,
    fix: gtk::Button,
}

impl StatusRow {
    pub fn new(row: adw::ExpanderRow, icon: gtk::Image, fix: gtk::Button) -> Self {
        Self { row, icon, fix }
    }

    pub fn set_state(&self, state: CefState) {
        self.row.set_title(&row_title(state));
        self.row.set_subtitle(&row_subtitle(state));
        self.icon.set_icon_name(Some(icon_name(state)));
        // The row carries the state in the stock colour class, the icon only
        // needs to dim when there is nothing to report.
        retint(&self.row, tone(state));
        self.icon.remove_css_class("dim-label");
        if state == CefState::Off {
            self.icon.add_css_class("dim-label");
        }
        // Restarting Steam cannot clear a port held by another program, so the
        // button only appears when a restart is the actual fix.
        self.fix.set_visible(state == CefState::NeedsRestart);
    }
}

/// Keep the library banner in step with the real state. The banner is the
/// stock `Adw.Banner`: libadwaita 1.5 paints its background on an inner node,
/// so its tone cannot be tinted from here and the text has to carry the
/// difference between a blocked port and a missing debug port.
pub fn apply_banner(banner: &adw::Banner, state: CefState) {
    let (reveal, title, action) = match state {
        CefState::NeedsRestart => (
            true,
            tr("Live artwork needs a Steam restart"),
            Some(tr("Restart Steam")),
        ),
        CefState::PortBusy => (
            true,
            tr("Live artwork is blocked: port 8080 is used by another program"),
            None,
        ),
        _ => (false, String::new(), None),
    };
    banner.set_title(&title);
    banner.set_button_label(action.as_deref());
    // The library banner belongs to the main window; while a dialog is open
    // its own row/toast carries the state, so do not reveal a banner behind
    // the sheet.
    banner.set_revealed(reveal && !crate::dialog_is_open());
}

/// Re-probe and update the banner. The probe does HTTP, so it runs off the
/// main loop.
pub fn refresh_banner(refs: &Rc<UiRefs>) {
    let banner = refs.cef_banner.clone();
    ui_common::run_async(detect, move |state| apply_banner(&banner, state));
}

/// Keep the banner fresh while the window is on screen: Steam can be opened
/// or closed behind the app, and the debug port can die when Steam restarts.
pub fn start_banner_watch(refs: &Rc<UiRefs>) {
    refresh_banner(refs);
    let refs = refs.clone();
    glib::timeout_add_local(Duration::from_secs(20), move || {
        if refs.window.is_mapped() {
            refresh_banner(&refs);
        }
        glib::ControlFlow::Continue
    });
}

/// Restart Steam after the usual warning, then run `done` so the caller can
/// re-read the state. Shared by the preferences row and the library banner.
pub fn restart_steam(refs: &Rc<UiRefs>, parent: &impl IsA<gtk::Widget>, done: impl Fn() + 'static) {
    let alert = adw::AlertDialog::builder()
        .heading(tr("Restart Steam?"))
        .body(tr(
            "Steam will close running games and start again. Use this only when no game is running.",
        ))
        .build();
    alert.add_response("cancel", &tr("Cancel"));
    alert.add_response("restart", &tr("Restart"));
    alert.set_response_appearance("restart", adw::ResponseAppearance::Suggested);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");

    let refs = refs.clone();
    let done = Rc::new(done);
    alert.connect_response(None, move |_, response| {
        if response != "restart" {
            return;
        }
        let refs = refs.clone();
        let done = done.clone();
        ui_common::run_async(live_artwork::restart_steam, move |result| match result {
            Ok(()) => {
                crate::toast_in_context(&refs, &tr("Steam is restarting"));
                let refs = refs.clone();
                glib::timeout_add_seconds_local_once(5, move || {
                    done();
                    refresh_banner(&refs);
                });
            }
            Err(error) => {
                crate::toast_in_context(&refs, &error.to_string());
            }
        });
    });
    crate::track_dialog(alert.upcast_ref());
    alert.present(Some(parent));
}

#[cfg(test)]
mod tests {
    use super::{CefState, classify};

    #[test]
    fn disabled_always_wins() {
        assert_eq!(classify(false, true, true, true), CefState::Off);
        assert_eq!(classify(false, false, false, false), CefState::Off);
    }

    #[test]
    fn an_answering_port_is_active() {
        assert_eq!(classify(true, true, true, true), CefState::Active);
        assert_eq!(classify(true, true, false, false), CefState::Active);
    }

    #[test]
    fn a_busy_port_outranks_a_steam_restart() {
        assert_eq!(classify(true, false, true, true), CefState::PortBusy);
    }

    #[test]
    fn running_steam_without_the_port_needs_a_restart() {
        assert_eq!(classify(true, false, false, true), CefState::NeedsRestart);
    }

    #[test]
    fn a_closed_steam_only_waits() {
        assert_eq!(classify(true, false, false, false), CefState::SteamStopped);
    }
}
