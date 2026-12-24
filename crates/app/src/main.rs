#![cfg_attr(windows, windows_subsystem = "windows")]

use gtk::gdk::prelude::*;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
#[cfg(debug_assertions)]
use nonsteam_core::paths;
use nonsteam_core::{live_artwork, sgdb, steam};

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
#[cfg(debug_assertions)]
use std::time::Duration;

mod add_dialog;
mod add_search;
mod art_card;
mod artwork_ui;
mod drop;
mod edit_dialog;
mod flow_keys;
mod grid_keys;
mod help_dialog;
mod i18n;
mod image_cache;
mod import_dialog;
mod library;
mod live_status;
mod match_picker;
mod preferences_dialog;
mod preview_viewer;
mod setup_dialog;
mod tilt_picture;
mod ui_common;
mod update;
#[cfg(windows)]
mod windows_drop;
mod zoom_view;

use i18n::{tr, tr_args};

const APP_ID: &str = "io.github.justadreamerfl.NonSteamGamesRs";
const UI_PREFIX: &str = "/io/github/justadreamerfl/NonSteamGamesRs/ui";
const ICONS_PREFIX: &str = "/io/github/justadreamerfl/NonSteamGamesRs/icons";
const APP_ICON: &str = "nonsteam-games";
pub(crate) const APP_ICON_MARK: &str = "nonsteam-games-mark";

#[derive(Clone)]
pub(crate) struct UiRefs {
    pub window: adw::ApplicationWindow,
    pub library_grid: library::LibraryGrid,
    pub toast: adw::ToastOverlay,
    pub menu_button: gtk::MenuButton,
    pub scroller: gtk::ScrolledWindow,
    pub empty_page: adw::StatusPage,
    pub empty_button: gtk::Button,
    pub cef_banner: adw::Banner,
    /// True when the app was started with a Slovak keyboard layout: digits
    /// are on Shift and `?` is Shift+`,` (see `slovak_keyboard_layout`).
    pub keyboard_sk: bool,
}

pub(crate) fn ui_builder(name: &str) -> gtk::Builder {
    gtk::Builder::from_resource(&format!("{UI_PREFIX}/{name}.ui"))
}

struct DialogEntry {
    /// What the dialog is for, so a second click on the same opener can find
    /// the copy already on screen. `None` for alerts, which are never merged.
    kind: Option<&'static str>,
    handle: glib::WeakRef<adw::Dialog>,
}

/// The platform's primary shortcut modifier.
///
/// GTK 4 makes `<Primary>` an alias for `<Control>` everywhere, so the macOS
/// Command key has to be addressed as `<Meta>` explicitly. Action
/// accelerators and the rows of the stock shortcuts dialog both come from
/// here, so they can never disagree.
#[cfg(target_os = "macos")]
const SHORTCUT_MODIFIER: &str = "<Meta>";
#[cfg(not(target_os = "macos"))]
const SHORTCUT_MODIFIER: &str = "<Control>";

/// Accelerator for an action, e.g. `shortcut_accel("n")` -> `<Meta>n` on macOS
/// and `<Control>n` elsewhere.
fn shortcut_accel(key: &str) -> String {
    format!("{SHORTCUT_MODIFIER}{key}")
}

thread_local! {
    /// Dialogs presented on the main window, oldest first. Ctrl+W closes the
    /// topmost one before it closes the window itself.
    static DIALOG_STACK: RefCell<Vec<DialogEntry>> =
        const { RefCell::new(Vec::new()) };
    /// Cards with a hover fade still in flight, so a fast in and out retargets
    /// the same card instead of stacking two animations on it.
    static HOVER_ANIMATIONS: RefCell<Vec<(glib::WeakRef<gtk::Widget>, adw::TimedAnimation)>> =
        const { RefCell::new(Vec::new()) };
}

/// Close the topmost dialog, or run `fallback` when nothing is open.
///
/// Shared by the `win.close-window` action and the capture-phase shortcut
/// below, because macOS does not deliver Cmd+W to the action accelerators.
fn close_step(fallback: impl FnOnce()) {
    if !close_top_dialog() {
        fallback();
    }
}

/// Catch the primary close chord before anything else sees it.
///
/// On macOS the accelerator never resolves inside a dialog window, and the
/// stock `win.close` wants the same chord, so the close chord is handled by a
/// capture-phase key controller on every surface the app owns.
fn install_close_shortcut(widget: &impl IsA<gtk::Widget>, fallback: impl Fn() + 'static) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _code, state| {
        if is_close_chord(key, state) {
            close_step(&fallback);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    widget.add_controller(keys);
}

/// The platform's close chord: Cmd+W on macOS, Ctrl+W elsewhere.
fn is_close_chord(key: gtk::gdk::Key, state: gtk::gdk::ModifierType) -> bool {
    #[cfg(target_os = "macos")]
    let modifier = gtk::gdk::ModifierType::META_MASK;
    #[cfg(not(target_os = "macos"))]
    let modifier = gtk::gdk::ModifierType::CONTROL_MASK;
    key == gtk::gdk::Key::w
        && state.contains(modifier)
        && !state.contains(gtk::gdk::ModifierType::ALT_MASK)
}

const HOVER_ANIMATION_MS: u32 = 150;

/// Fade a card layer to `to` from wherever it is now, so leaving mid-fade
/// continues from the current frame instead of jumping back to full opacity.
pub(crate) fn animate_card_opacity(widget: &gtk::Widget, to: f64) {
    HOVER_ANIMATIONS.with(|slot| {
        let mut animations = slot.borrow_mut();
        animations.retain(|(watched, animation)| {
            watched.upgrade().is_some() && animation.state() == adw::AnimationState::Playing
        });
        if let Some((_, previous)) = animations
            .iter()
            .find(|(watched, _)| watched.upgrade().as_ref() == Some(widget))
        {
            previous.pause();
        }
        animations.retain(|(watched, _)| watched.upgrade().as_ref() != Some(widget));

        let target = adw::PropertyAnimationTarget::new(widget, "opacity");
        let animation =
            adw::TimedAnimation::new(widget, widget.opacity(), to, HOVER_ANIMATION_MS, target);
        animation.set_easing(adw::Easing::EaseOutCubic);
        animation.play();
        let watched = glib::WeakRef::new();
        watched.set(Some(widget));
        animations.push((watched, animation));
    });
}

fn push_dialog(kind: Option<&'static str>, dialog: &adw::Dialog) {
    let handle = glib::WeakRef::new();
    handle.set(Some(dialog));
    {
        // libadwaita keeps a closed dialog's widget alive while callbacks still
        // hold it and leaves its visible flag set, so closing is what frees the
        // slot: only this signal knows the dialog is really gone. Without it a
        // closed dialog would keep blocking its opener and hijacking Ctrl+W.
        let closed = handle.clone();
        dialog.connect_closed(move |_| forget_dialog(&closed));
    }
    DIALOG_STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        stack.retain(|entry| entry.handle.upgrade().is_some());
        stack.push(DialogEntry { kind, handle });
    });

    // Debug harness: sample the size each dialog ends up with, next to the
    // natural height its own content asks for. Used to verify that dialogs are
    // sized by libadwaita instead of a fixed number.
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        let title = dialog.title().to_string();
        dialog.connect_map(move |dialog| {
            let dialog = dialog.clone();
            let title = title.clone();
            // NONSTEAM_TEST_METRICS_MS samples faster, for watching a size
            // transition (picking an executable, an expanded row) frame by frame.
            let interval = std::env::var("NONSTEAM_TEST_METRICS_MS")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(1000)
                .max(20);
            let limit = if interval < 1000 { 200 } else { 12 };
            let mut samples = 0u32;
            glib::timeout_add_local(Duration::from_millis(interval), move || {
                samples += 1;
                let natural = dialog
                    .child()
                    .map(|child| {
                        child
                            .measure(gtk::Orientation::Vertical, dialog.content_width())
                            .1
                    })
                    .unwrap_or(0);
                let (child_w, child_h) = dialog
                    .child()
                    .map(|child| (child.width(), child.height()))
                    .unwrap_or((0, 0));
                let child_min_h = dialog
                    .child()
                    .map(|child| {
                        child
                            .measure(gtk::Orientation::Vertical, dialog.content_width())
                            .0
                    })
                    .unwrap_or(0);
                println!(
                    "DIALOG-METRICS t_ms={} sample={samples} title={title:?} w={} h={} content_w={} content_h={} follows={} child_natural_h={natural} child_min_h={child_min_h} child_w={child_w} child_h={child_h} parts=[{}] scrollers=[{}]",
                    glib::monotonic_time() / 1000,
                    dialog.width(),
                    dialog.height(),
                    dialog.content_width(),
                    dialog.content_height(),
                    dialog.follows_content_size(),
                    child_parts_info(&dialog),
                    scroller_info(&dialog)
                );
                if samples >= limit {
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
    }
}

/// Debug harness: allocation and measured sizes of the dialog child's own
/// children, to see how the total natural height is composed.
#[cfg(debug_assertions)]
fn child_parts_info(dialog: &adw::Dialog) -> String {
    let Some(child) = dialog.child() else {
        return String::new();
    };
    let width = dialog.content_width();
    let mut parts = Vec::new();
    let mut current = child.first_child();
    while let Some(node) = current {
        let (min_h, nat_h, _, _) = node.measure(gtk::Orientation::Vertical, width);
        let (min_w, nat_w, _, _) = node.measure(gtk::Orientation::Horizontal, -1);
        parts.push(format!(
            "{} alloc={}x{} min={} nat={} min_w={} nat_w={}",
            node.type_().name(),
            node.width(),
            node.height(),
            min_h,
            nat_h,
            min_w,
            nat_w
        ));
        current = node.next_sibling();
    }
    parts.join(";")
}

/// Debug harness: the adjustment of every scrolled window inside a dialog.
/// When the sheet height and the measured natural height agree but a
/// scrollbar still shows on hover, the gap lives here: `upper` is what the
/// content asked for and `page` is the viewport it actually got.
#[cfg(debug_assertions)]
fn scroller_info(dialog: &adw::Dialog) -> String {
    let Some(child) = dialog.child() else {
        return String::new();
    };
    let mut stack = vec![child];
    let mut infos = Vec::new();
    while let Some(widget) = stack.pop() {
        if let Ok(scroller) = widget.clone().downcast::<gtk::ScrolledWindow>() {
            let adjustment = scroller.vadjustment();
            let (scroller_min_h, scroller_nat_h, _, _) =
                scroller.measure(gtk::Orientation::Vertical, scroller.width());
            infos.push(format!(
                "upper={:.0} page={:.0} value={:.0} vpol={:?} vbar={} alloc={}x{} child_alloc={} min_h={scroller_min_h} nat_h={scroller_nat_h}",
                adjustment.upper(),
                adjustment.page_size(),
                adjustment.value(),
                scroller.vscrollbar_policy(),
                scroller.vscrollbar().is_visible(),
                scroller.width(),
                scroller.height(),
                scroller.child().map(|child| child.height()).unwrap_or(-1)
            ));
        }
        let mut current = widget.first_child();
        while let Some(node) = current {
            stack.push(node.clone());
            current = node.next_sibling();
        }
    }
    infos.join(";")
}

fn forget_dialog(closed: &glib::WeakRef<adw::Dialog>) {
    let Some(closed) = closed.upgrade() else {
        DIALOG_STACK.with(|stack| stack.borrow_mut().retain(|e| e.handle.upgrade().is_some()));
        return;
    };
    DIALOG_STACK.with(|stack| {
        stack
            .borrow_mut()
            .retain(|entry| match entry.handle.upgrade() {
                Some(open) => open != closed,
                None => false,
            });
    });
}

/// True when `dialog` is the newest open dialog in the tracked stack. A
/// capture-phase Escape handler on a shared surface uses this so it only
/// closes its own sheet and lets a child dialog above it handle the key.
pub(crate) fn dialog_is_top(dialog: &adw::Dialog) -> bool {
    DIALOG_STACK.with(|stack| {
        stack
            .borrow()
            .iter()
            .rev()
            .find_map(|entry| entry.handle.upgrade())
            .is_some_and(|top| top == *dialog)
    })
}

/// True when a dialog of `kind` is already open.
///
/// A fast double click delivers both clicks before the first dialog has taken
/// input, which used to build two dialogs and stack them. Every opener asks
/// this first and drops the second click instead.
pub(crate) fn dialog_open(kind: &str) -> bool {
    DIALOG_STACK.with(|stack| {
        stack
            .borrow()
            .iter()
            .any(|entry| entry.kind == Some(kind) && entry.handle.upgrade().is_some())
    })
}

fn find_toast_overlay(widget: &gtk::Widget) -> Option<adw::ToastOverlay> {
    if let Ok(overlay) = widget.clone().downcast::<adw::ToastOverlay>() {
        return Some(overlay);
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(overlay) = find_toast_overlay(&current) {
            return Some(overlay);
        }
        child = current.next_sibling();
    }
    None
}

/// A dialog without a toast overlay gets one around its content, so toasts
/// shown while it is open land on the sheet instead of behind it on the
/// main window.
fn ensure_dialog_toast_overlay(dialog: &adw::Dialog) {
    if dialog.clone().downcast::<adw::PreferencesDialog>().is_ok() {
        return;
    }
    let Some(child) = dialog.child() else {
        return;
    };
    if find_toast_overlay(&child).is_some() {
        return;
    }
    dialog.set_child(None::<&gtk::Widget>);
    let overlay = adw::ToastOverlay::new();
    overlay.set_child(Some(&child));
    dialog.set_child(Some(&overlay));
}

/// Toast that tells the user Steam has to be closed while live artwork is
/// off, with an action that closes the sheet and opens Preferences focused on
/// the live artwork switch.
pub(crate) fn toast_enable_live(
    refs: &Rc<UiRefs>,
    overlay: &adw::ToastOverlay,
    close_dialog: Option<&adw::Dialog>,
    text: &str,
) {
    let toast = ui_common::new_toast(text);
    toast.set_button_label(Some(&tr("Enable live artwork")));
    let refs = refs.clone();
    let close_dialog = close_dialog.cloned();
    toast.connect_button_clicked(move |_| {
        if let Some(dialog) = &close_dialog {
            dialog.close();
        }
        let refs = refs.clone();
        // Let the closing sheet finish before Preferences presents over the
        // main window, otherwise both are briefly stacked.
        glib::timeout_add_local_once(std::time::Duration::from_millis(160), move || {
            preferences_dialog::open_preferences_dialog_focus_live(&refs);
        });
    });
    overlay.add_toast(toast);
}

/// Show a toast on the topmost open dialog that has a toast target, or on the
/// main window when no dialog is open. Returns whether a dialog took it.
pub(crate) fn toast_in_context(refs: &Rc<UiRefs>, text: &str) -> bool {
    let delivered = DIALOG_STACK.with(|stack| {
        let entries = stack.borrow();
        for entry in entries.iter().rev() {
            let Some(dialog) = entry.handle.upgrade() else {
                continue;
            };
            if let Ok(preferences) = dialog.clone().downcast::<adw::PreferencesDialog>() {
                preferences.add_toast(ui_common::new_toast(text));
                return true;
            }
            if let Some(child) = dialog.child()
                && let Some(overlay) = find_toast_overlay(&child)
            {
                overlay.add_toast(ui_common::new_toast(text));
                return true;
            }
        }
        false
    });
    if !delivered {
        ui_common::toast(&refs.toast, text);
    }
    delivered
}

/// Track a dialog and present it on `parent`, unless one of the same kind is
/// already open. Returns whether this call presented anything.
pub(crate) fn present_dialog(
    kind: &'static str,
    dialog: &adw::Dialog,
    parent: &impl IsA<gtk::Widget>,
) -> bool {
    if dialog_open(kind) {
        return false;
    }
    ensure_dialog_toast_overlay(dialog);
    // Pin the fitting height from measures before the stock presentation
    // animation draws its first frame, so the sheet never steps to its
    // fitting height a frame into the slide. About keeps libadwaita's own
    // sizing; the artwork picker and the variant editor also use the stock
    // sizing so they stay stable while the window is resized, and every
    // other dialog here already runs the fit system after presenting.
    if kind != "about"
        && kind != "shortcuts"
        && kind != "artwork-preview"
        && kind != "artwork-picker"
        && kind != "variants"
    {
        ui_common::pin_dialog_height_before_present(dialog, parent);
    }
    push_dialog(Some(kind), dialog);
    arm_dialog_shortcuts(dialog);
    install_mouse_back(dialog);
    dialog.present(Some(parent));
    ui_common::mark_dialog_presented(dialog);
    true
}

/// Record a dialog so `Ctrl+W` can find and close it. Call right before
/// presenting it, after the dialog is fully built. Alerts call this directly:
/// they are already modal to their parent and need no click guard.
pub(crate) fn track_dialog(dialog: &adw::Dialog) {
    push_dialog(None, dialog);
    arm_dialog_shortcuts(dialog);
    install_mouse_back(dialog);
}

/// Give a dialog its own close chord.
///
/// `Adw.Dialog` is not a widget, so the shortcut lives on its content root. The
/// controller runs at global scope, which is what makes it win over the stock
/// close accelerator on macOS.
fn arm_dialog_shortcuts(dialog: &adw::Dialog) {
    let Some(content) = dialog.child() else {
        return;
    };
    let handle = dialog.clone();
    install_close_shortcut(&content, move || {
        handle.close();
    });
}

/// Go back one page in a dialog's navigation stack. Stock libadwaita does
/// not close a dialog for the mouse back button, so neither does this for
/// ordinary dialogs: one without a page to pop ignores the button. The
/// preview viewer is the exception because its header carries a Back button,
/// so the mouse back button closes (pops) the preview.
fn dialog_go_back(dialog: &adw::Dialog) -> bool {
    if let Some(navigation) = find_navigation_view(dialog)
        && navigation.pop()
    {
        return true;
    }
    let kind = DIALOG_STACK.with(|stack| {
        stack
            .borrow()
            .iter()
            .rev()
            .find(|entry| entry.handle.upgrade().as_ref() == Some(dialog))
            .and_then(|entry| entry.kind)
    });
    if kind == Some("artwork-preview") {
        dialog.close();
        return true;
    }
    false
}

/// Mouse back button on Windows, called from the window procedure before GTK
/// translates the XBUTTON1 event. Linux/macOS dialogs get the same gesture
/// controller from `install_mouse_back`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn mouse_back() {
    let target = DIALOG_STACK.with(|stack| {
        stack
            .borrow()
            .iter()
            .rev()
            .find_map(|entry| entry.handle.upgrade())
    });
    if let Some(dialog) = target {
        let _ = dialog_go_back(&dialog);
    }
}

/// Button 8 is the X11 mouse back button, the same one the preview viewer
/// already listens to. Every other dialog gets it centrally so Back works
/// with the mouse wherever a keyboard has Escape or Alt+Left.
fn install_mouse_back(dialog: &adw::Dialog) {
    let target: gtk::Widget = dialog
        .child()
        .unwrap_or_else(|| dialog.clone().upcast::<gtk::Widget>());
    let dialog_weak = dialog.downgrade();
    let back = gtk::GestureClick::new();
    back.set_button(8);
    back.connect_pressed(move |_, _, _, _| {
        if let Some(dialog) = dialog_weak.upgrade()
            && dialog_is_top(&dialog)
        {
            // AdwNavigationView already pops a page on the mouse back
            // button; stepping in here too would go back two pages. Only the
            // dialogs it ignores (the preview viewer) need this path.
            if find_navigation_view(&dialog).is_none() {
                let _ = dialog_go_back(&dialog);
            }
        }
    });
    target.add_controller(back);
}

/// Close the topmost dialog that is still open. Returns false when no dialog is
/// open, letting the caller close the window instead. Closed dialogs drop out
/// of the stack through their own `closed` signal, so the last entry is the one
/// on top.
fn close_top_dialog() -> bool {
    let target = DIALOG_STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        while let Some(entry) = stack.pop() {
            if let Some(dialog) = entry.handle.upgrade() {
                return Some(dialog);
            }
        }
        None
    });
    match target {
        Some(dialog) => {
            dialog.close();
            true
        }
        None => false,
    }
}

fn register_resources() {
    static DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/resources.gresource"));
    let resource = gio::Resource::from_data(&glib::Bytes::from_static(DATA))
        .expect("embedded UI resources are valid");
    gio::resources_register(&resource);
}

// The app ships its own icons instead of borrowing theme icons such as
// applications-games-symbolic, whose artwork differs between themes (Adwaita
// draws two stacked controllers). Exposing the bundled copies on the display's
// icon theme makes `nonsteam-games` and `nonsteam-games-mark` resolve
// everywhere the app asks for them.
fn install_icons() {
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::IconTheme::for_display(&display).add_resource_path(ICONS_PREFIX);
    }
}

fn main() -> glib::ExitCode {
    i18n::init();
    register_resources();
    // Open the display before GApplication registration. libadwaita creates
    // its style manager from an application signal, and on Windows that can
    // run before GtkApplication has opened the display, which crashes GTK in
    // its display settings query.
    let _ = gtk::init();
    update::check_in_background();
    let app_id = if std::env::var_os("NONSTEAM_DEV").is_some() {
        format!("{APP_ID}.Devel")
    } else {
        APP_ID.to_string()
    };
    let app = adw::Application::builder().application_id(app_id).build();
    app.connect_activate(build_ui);
    app.run()
}

/// Route a native file drop through the shared drop receiver stack: an open
/// dialog takes it first, otherwise Add Game opens with the file chosen.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn window_drop(path: PathBuf) -> bool {
    drop::deliver(path)
}

fn build_ui(app: &adw::Application) {
    install_css();
    install_icons();
    let builder = ui_builder("window");
    let window: adw::ApplicationWindow = builder.object("window").expect("window");
    window.set_application(Some(app));
    window.set_icon_name(Some(APP_ICON));
    let add: gtk::Button = builder.object("add_button").expect("add button");
    let menu_button: gtk::MenuButton = builder.object("menu_button").expect("menu button");
    let toast: adw::ToastOverlay = builder.object("toast").expect("toast overlay");
    let scroller: gtk::ScrolledWindow = builder.object("scroller").expect("library scroller");
    let empty_page: adw::StatusPage = builder.object("empty_page").expect("empty state");
    let empty_button: gtk::Button = builder
        .object("empty_add_button")
        .expect("empty state add button");
    let window_title: adw::WindowTitle = builder.object("window_title").expect("window title");
    let cef_banner: adw::Banner = builder.object("cef_banner").expect("cef banner");
    let main_overlay: gtk::Overlay = builder.object("main_overlay").expect("main overlay");
    let main_drop_overlay = drop::build_overlay(
        &tr("Drop the game file here"),
        &tr("It will be used for the game."),
    );
    main_overlay.add_overlay(&main_drop_overlay);
    drop::register_overlay(&main_drop_overlay);

    window.set_title(Some(&tr("nonsteam games")));
    window_title.set_title(&tr("nonsteam games"));
    add.set_tooltip_text(Some(&tr("Add a non-Steam game")));
    menu_button.set_tooltip_text(Some(&tr("Main menu")));
    empty_page.set_title(&tr("No non-Steam games"));
    empty_page.set_description(Some(&tr(
        "Use the + button to add a game to your Steam library.",
    )));
    empty_button.set_label(&tr("Add Game…"));

    menu_button.set_menu_model(Some(&build_menu()));

    // The library grid is a custom widget (centered rows, own measure), so
    // the blueprint scroller is empty and the grid becomes its child here.
    let library_grid = library::LibraryGrid::new();
    // The grid reports its full stack as its minimum height (that is what
    // makes the scroller overflow), and `min-content-height` caps the window
    // floor at one row so the window stays shrinkable while the extra rows
    // scroll under the stock Adwaita overlay scrollbar. Without the full
    // stack as the minimum the scroller took the child's height as the
    // viewport height and clipped the rows below the fold.
    scroller.set_min_content_height(library::MIN_HEIGHT);
    scroller.set_child(Some(&library_grid));

    let refs = Rc::new(UiRefs {
        window: window.clone(),
        library_grid,
        toast,
        menu_button,
        scroller,
        empty_page,
        empty_button: empty_button.clone(),
        cef_banner,
        keyboard_sk: slovak_keyboard_layout(),
    });

    // One drop stack for the whole window: this base receiver opens Add
    // Game with the dropped file; an open Add or Edit dialog pushes a newer
    // receiver over it and pops it again when it closes. The single GTK
    // drop target lives on the toplevel window itself, so a drag over the
    // dimmed area behind a modal sheet is caught too; every layer shares the
    // same overlay state.
    {
        let refs_for_window_drop = refs.clone();
        drop::push_receiver(Rc::new(move |path: PathBuf| {
            add_dialog::open_add_dialog_with(&refs_for_window_drop, Some(path));
        }));
    }
    #[cfg(not(windows))]
    drop::install_target(&main_overlay);

    grid_keys::install(&refs);
    library::install_reflow(&refs);
    library::refresh(&refs);
    // The header's add button takes the first focus so the grid does not start
    // with an invisible focus on its first card. A first Tab then walks the
    // grid from that card on, which is what a keyboard user expects.
    add.grab_focus();

    add.connect_clicked({
        let refs = refs.clone();
        move |_| add_dialog::open_add_dialog(&refs)
    });
    empty_button.connect_clicked({
        let refs = refs.clone();
        move |_| add_dialog::open_add_dialog(&refs)
    });

    let refresh_action = gio::SimpleAction::new("refresh", None);
    refresh_action.connect_activate({
        let refs = refs.clone();
        move |_, _| {
            library::refresh(&refs);
            ui_common::toast(&refs.toast, &tr("Library refreshed"));
        }
    });
    window.add_action(&refresh_action);

    let add_action = gio::SimpleAction::new("add-game", None);
    add_action.connect_activate({
        let refs = refs.clone();
        move |_, _| add_dialog::open_add_dialog(&refs)
    });
    window.add_action(&add_action);

    let shortcuts_action = gio::SimpleAction::new("shortcuts", None);
    shortcuts_action.connect_activate({
        let refs = refs.clone();
        move |_, _| show_shortcuts(&refs)
    });
    window.add_action(&shortcuts_action);

    if app.lookup_action("quit").is_none() {
        let quit_action = gio::SimpleAction::new("quit", None);
        quit_action.connect_activate({
            let app = app.clone();
            move |_, _| app.quit()
        });
        app.add_action(&quit_action);
    }

    let close_window_action = gio::SimpleAction::new("close-window", None);
    close_window_action.connect_activate({
        let window = window.clone();
        move |_, _| {
            close_step(|| window.close());
        }
    });
    window.add_action(&close_window_action);
    install_close_shortcut(&window, {
        let window = window.clone();
        move || window.close()
    });

    let preferences_action = gio::SimpleAction::new("preferences", None);
    preferences_action.connect_activate({
        let refs = refs.clone();
        move |_, _| preferences_dialog::open_preferences_dialog(&refs, false)
    });
    window.add_action(&preferences_action);

    // Same sheet as Preferences, only with the check already running, so there
    // is one place that owns update state instead of a second dialog.
    let check_updates_action = gio::SimpleAction::new("check-updates", None);
    check_updates_action.connect_activate({
        let refs = refs.clone();
        move |_, _| preferences_dialog::open_preferences_dialog(&refs, true)
    });
    window.add_action(&check_updates_action);

    let help_action = gio::SimpleAction::new("help", None);
    help_action.connect_activate({
        let refs = refs.clone();
        move |_, _| help_dialog::open_help_dialog(&refs)
    });
    window.add_action(&help_action);

    let import_action = gio::SimpleAction::new("import", None);
    import_action.connect_activate({
        let refs = refs.clone();
        move |_, _| import_dialog::open_import_dialog(&refs)
    });
    window.add_action(&import_action);

    let about_action = gio::SimpleAction::new("about", None);
    about_action.connect_activate({
        let refs = refs.clone();
        move |_, _| show_about(&refs)
    });
    window.add_action(&about_action);

    for (action, accelerator) in [
        ("win.add-game", shortcut_accel("n")),
        ("win.refresh", shortcut_accel("r")),
        ("win.shortcuts", shortcut_accel("question")),
        ("win.preferences", shortcut_accel("comma")),
        ("win.help", "F1".to_string()),
        ("win.close-window", shortcut_accel("w")),
        ("app.quit", shortcut_accel("q")),
    ] {
        app.set_accels_for_action(action, &[accelerator.as_str()]);
    }

    cef_banner_for_clicks(refs.clone());

    window.present();
    #[cfg(windows)]
    windows_drop::install(window.upcast_ref::<gtk::Window>(), Rc::new(drop::set_hover));
    live_status::start_banner_watch(&refs);

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_MAXIMIZE").is_some() {
        let window = window.clone();
        let delay_ms = std::env::var("NONSTEAM_TEST_MAXIMIZE_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(500);
        glib::timeout_add_local_once(std::time::Duration::from_millis(delay_ms), move || {
            window.maximize()
        });
    }

    // A synthetic Half-Life 2 edit dialog on its own env name, so it cannot
    // stack on top of the real first-game hook below when both are set.
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_FAKE_EDIT").is_some() {
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            let game = steam::LibraryGame {
                appid: 999_999,
                name: "Half-Life 2".to_string(),
                exe: String::new(),
                icon: std::path::PathBuf::new(),
                portrait: None,
                wide: None,
                hero: None,
            };
            edit_dialog::open_edit_dialog(&refs, &game);
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_IMPORT").is_some() {
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            import_dialog::open_import_dialog(&refs);
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_ADD").is_some() {
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            let initial = std::env::var_os("NONSTEAM_TEST_ADD_EXE").map(std::path::PathBuf::from);
            add_dialog::open_add_dialog_with(&refs, initial);
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DOUBLE_ADD").is_some() {
        // Two clicks delivered in the same turn, the way a fast double click
        // can reach the button before the new dialog has taken over input.
        let add = add.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            add.emit_clicked();
            add.emit_clicked();
        });
    }

    if !sgdb::has_key() && !sgdb::setup_dismissed() {
        let refs = refs.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            let toast_refs = refs.clone();
            setup_dialog::open_setup_dialog(
                &refs,
                &refs.window,
                || {},
                move || {
                    ui_common::toast(&toast_refs.toast, &tr("SteamGridDB API key saved"));
                },
            );
        });
    }

    #[cfg(debug_assertions)]
    if let Ok(ms) = std::env::var("NONSTEAM_TEST_EXIT_MS")
        && let Ok(ms) = ms.parse::<u64>()
    {
        let app = app.clone();
        glib::timeout_add_seconds_local_once((ms / 1000).max(1) as u32, move || {
            app.quit();
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_EDIT").is_some()
        && let Some(root) = paths::steam_root()
    {
        // NONSTEAM_TEST_OPEN_GAME picks the first shortcut whose name contains
        // the value, so a specific game's dialogs can be probed in a library
        // with several shortcuts. Without it the first game opens as before.
        let wanted = std::env::var("NONSTEAM_TEST_OPEN_GAME")
            .ok()
            .map(|value| value.to_lowercase());
        let games = steam::list_games(&root, None).unwrap_or_default();
        let game = games
            .iter()
            .find(|game| {
                wanted
                    .as_ref()
                    .is_none_or(|needle| game.name.to_lowercase().contains(needle))
            })
            .cloned();
        if let Some(game) = game {
            let refs = refs.clone();
            glib::timeout_add_seconds_local_once(1, move || {
                edit_dialog::open_edit_dialog(&refs, &game);
            });
        }
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_SETUP").is_some() {
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            let toast_refs = refs.clone();
            setup_dialog::open_setup_dialog(
                &refs,
                &refs.window,
                || {},
                move || {
                    ui_common::toast(&toast_refs.toast, &tr("SteamGridDB API key saved"));
                },
            );
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_SHORTCUTS").is_some() {
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            show_shortcuts(&refs);
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_SIMPLE_DIALOG").is_some() {
        let simple = adw::Dialog::builder()
            .title("SIMPLE DIALOG VISIBLE")
            .content_width(400)
            .content_height(300)
            .build();
        let label = gtk::Label::new(Some("SIMPLE DIALOG VISIBLE"));
        label.set_vexpand(true);
        simple.set_child(Some(&label));
        simple.present(Some(&window));
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_PREFERENCES").is_some() {
        let refs = refs.clone();
        let check = std::env::var_os("NONSTEAM_TEST_CHECK_UPDATES").is_some();
        glib::timeout_add_seconds_local_once(1, move || {
            preferences_dialog::open_preferences_dialog(&refs, check);
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_HELP").is_some() {
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            help_dialog::open_help_dialog(&refs);
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_ABOUT").is_some() {
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            show_about(&refs);
        });
    }
}

pub(crate) fn rebuild_menu(refs: &UiRefs) {
    refs.menu_button.set_menu_model(Some(&build_menu()));
}

fn build_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let app_section = gio::Menu::new();
    app_section.append(Some(&tr("Preferences")), Some("win.preferences"));
    app_section.append(Some(&tr("Check for updates")), Some("win.check-updates"));
    app_section.append(Some(&tr("Import games from disk")), Some("win.import"));
    app_section.append(Some(&tr("Refresh library")), Some("win.refresh"));
    app_section.append(Some(&tr("Keyboard Shortcuts")), Some("win.shortcuts"));
    app_section.append(Some(&tr("Help")), Some("win.help"));
    menu.append_section(None, &app_section);

    let system_section = gio::Menu::new();
    system_section.append(Some(&tr("About nonsteam games")), Some("win.about"));
    system_section.append(Some(&tr("Quit")), Some("app.quit"));
    menu.append_section(None, &system_section);
    menu
}

/// The About dialog is the stock `Adw.AboutDialog`, built the way the Adwaita
/// demo builds its own: fill every slot the widget offers (comments, website,
/// issue url, developers, copyright, license type) and keep everything about
/// the build itself in the debug info page, which exists for exactly that
/// (`adw_demo_generate_debug_info()` in libadwaita's demo appends the GLib and
/// GTK versions the same way). The widget exposes no API for custom groups,
/// and both mirroring its template and walking its internal widget tree would
/// break on the next redesign.
fn show_about(refs: &UiRefs) {
    let dialog = adw::AboutDialog::builder()
        .application_name("nonsteam games")
        .application_icon(APP_ICON)
        .developer_name("JustAdreamerFL")
        .version(env!("CARGO_PKG_VERSION"))
        .website("https://github.com/JustAdreamerFL/nonsteam-games")
        .issue_url("https://github.com/JustAdreamerFL/nonsteam-games/issues")
        .copyright("© 2026 JustAdreamerFL")
        .license_type(gtk::License::Gpl20Only)
        .developers(glib::StrV::from(["JustAdreamerFL"]))
        .debug_info(about_debug_info())
        .debug_info_filename("nonsteam-games-debug-info.txt")
        .build();

    present_dialog("about", dialog.upcast_ref(), &refs.window);

    // Screenshot helper: pushes one of the pages the dialog keeps behind rows.
    #[cfg(debug_assertions)]
    if let Ok(action) = std::env::var("NONSTEAM_TEST_ABOUT")
        && !action.is_empty()
        && action != "none"
    {
        let dialog = dialog.clone();
        glib::timeout_add_seconds_local_once(2, move || {
            if let Some(navigation) = find_navigation_view(dialog.upcast_ref()) {
                navigation.push_by_tag(&action);
            }
        });
    }
}

/// What the debug info page shows: the build stack and the direct dependency
/// versions, laid out the way the Adwaita demo lays out its own debug info.
fn about_debug_info() -> String {
    let mut text = format!("nonsteam games {}\n", env!("CARGO_PKG_VERSION"));
    text.push_str("Build: ");
    text.push_str(&build_line());
    text.push_str("\n\n");

    text.push_str(&tr("Compiled against"));
    text.push_str(":\n");
    text.push_str(&format!(
        "- libadwaita: {}.{}.{}\n",
        adw::major_version(),
        adw::minor_version(),
        adw::micro_version()
    ));
    text.push_str(&format!(
        "- GTK: {}.{}.{}\n",
        gtk::major_version(),
        gtk::minor_version(),
        gtk::micro_version()
    ));
    let rust = env!("NONSTEAM_BUILD_RUST");
    if !rust.is_empty() {
        text.push_str(&format!("- Rust: {rust}\n"));
    }

    if let Some(runtime) = flatpak_runtime() {
        text.push('\n');
        text.push_str(&tr("Runtime"));
        text.push_str(":\n");
        text.push_str(&format!("- Flatpak: {runtime}\n"));
    }

    let libraries: Vec<(&str, &str)> = env!("NONSTEAM_LIBRARIES")
        .split('|')
        .filter_map(|entry| entry.split_once('='))
        .collect();
    if !libraries.is_empty() {
        text.push('\n');
        text.push_str(&format!("{} ({})\n", tr("Libraries"), libraries.len()));
        for (name, version) in libraries {
            text.push_str(&format!("- {name}: {version}\n"));
        }
    }

    text
}

/// Build identity for the debug info page: a run from source says so, a
/// packaged build names its tag, commit and date.
fn build_line() -> String {
    if env!("NONSTEAM_BUILD_LOCAL") == "1" {
        return tr("Local build");
    }
    let commit = env!("NONSTEAM_BUILD_COMMIT");
    let tag = env!("NONSTEAM_BUILD_TAG");
    let date = env!("NONSTEAM_BUILD_DATE");
    let mut text = if tag.is_empty() {
        format!("commit {commit}")
    } else {
        format!("{tag}, commit {commit}")
    };
    if !date.is_empty() {
        text.push_str(", ");
        text.push_str(date);
    }
    text
}

/// The Flatpak runtime this binary runs on, read from the sandbox metadata.
fn flatpak_runtime() -> Option<String> {
    let info = std::fs::read_to_string("/.flatpak-info").ok()?;
    let runtime = info
        .lines()
        .find_map(|line| line.strip_prefix("runtime="))?;
    let runtime = runtime.strip_prefix("runtime/").unwrap_or(runtime);
    let parts: Vec<&str> = runtime.split('/').collect();
    let name = parts.first()?;
    let arch = parts.get(1).copied().unwrap_or("");
    let version = parts.last().copied().unwrap_or("");
    Some(format!("{name} {version} ({arch})"))
}

fn find_navigation_view(dialog: &adw::Dialog) -> Option<adw::NavigationView> {
    let mut stack = vec![dialog.child()?];
    while let Some(widget) = stack.pop() {
        if let Ok(found) = widget.clone().downcast::<adw::NavigationView>() {
            return Some(found);
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            stack.push(next.clone());
            child = next.next_sibling();
        }
    }
    None
}

/// True when the current keyboard map puts `1` on Shift and `?` on
/// Shift+comma, the Slovak layout's shape. Read once after the display exists
/// so the shortcuts dialog matches the layout the app was started with.
fn slovak_keyboard_layout() -> bool {
    let Some(display) = gtk::gdk::Display::default() else {
        return false;
    };
    let one_shifted = display
        .map_keyval(gtk::gdk::Key::_1)
        .unwrap_or_default()
        .iter()
        .any(|key| key.level() == 1);
    let comma_codes: Vec<u32> = display
        .map_keyval(gtk::gdk::Key::comma)
        .unwrap_or_default()
        .iter()
        .map(|key| key.keycode())
        .collect();
    let question_shift_comma = display
        .map_keyval(gtk::gdk::Key::question)
        .unwrap_or_default()
        .iter()
        .any(|key| key.level() == 1 && comma_codes.contains(&key.keycode()));
    one_shifted && question_shift_comma
}

fn show_shortcuts(refs: &UiRefs) {
    // Stock libadwaita shortcuts dialog: the same widget every GNOME app
    // uses, with the app's accelerator section and every keyboard flow the
    // dialogs add (arrows, Enter/Space activation, Escape/back and the
    // artwork preview keys) listed here too.
    let dialog = adw::ShortcutsDialog::new();
    dialog.set_title(&tr("Keyboard Shortcuts"));
    dialog.set_content_width(560);

    let item =
        |section: &adw::ShortcutsSection, title: &str, accel: String, subtitle: Option<&str>| {
            let row = adw::ShortcutsItem::new(title, &accel);
            if let Some(subtitle) = subtitle {
                row.set_subtitle(subtitle);
            }
            section.add(row);
        };

    let general = adw::ShortcutsSection::new(Some(&tr("General")));
    for (title, accel) in [
        (tr("Add Game…"), shortcut_accel("n")),
        (tr("Refresh library"), shortcut_accel("r")),
        (tr("Preferences"), shortcut_accel("comma")),
        (
            tr("Keyboard Shortcuts…"),
            if refs.keyboard_sk {
                "<Shift><Control>comma".to_string()
            } else {
                shortcut_accel("question")
            },
        ),
        (tr("Help"), "F1".to_string()),
        (tr("Quit"), shortcut_accel("q")),
    ] {
        let subtitle =
            (title == tr("Keyboard Shortcuts…") && refs.keyboard_sk).then(|| tr("Also Ctrl+?."));
        item(&general, &title, accel, subtitle.as_deref());
    }
    item(
        &general,
        &tr("Close dialog or window"),
        shortcut_accel("w"),
        Some(&tr("Closes the topmost dialog first.")),
    );
    item(
        &general,
        &tr("Close dialog / go back"),
        "Escape".to_string(),
        Some(&tr(
            "Goes back one page in Add Game, otherwise closes the dialog.",
        )),
    );
    item(
        &general,
        &tr("Go back one page (mouse back button)"),
        "Mouse Back".to_string(),
        Some(&tr("In Add Game and the variant editor.")),
    );
    dialog.add(general);

    let navigation = adw::ShortcutsSection::new(Some(&tr("Navigation")));
    let arrows_help = tr("Library cards, artwork slots, picker tiles and search results.");
    for (title, accel) in [
        (tr("Move focus left"), "Left"),
        (tr("Move focus right"), "Right"),
        (tr("Move focus up"), "Up"),
        (tr("Move focus down"), "Down"),
    ] {
        item(&navigation, &title, accel.to_string(), Some(&arrows_help));
    }
    item(
        &navigation,
        &tr("Activate focused button or row"),
        "Return".to_string(),
        Some(&tr(
            "Confirms rows and buttons; runs a Steam search from its field.",
        )),
    );
    item(
        &navigation,
        &tr("Activate focused button"),
        "space".to_string(),
        Some(&tr("Alternative to Return on focused buttons.")),
    );
    item(
        &navigation,
        &tr("Open Edit Game"),
        "Return".to_string(),
        Some(&tr("On the focused library card.")),
    );
    item(
        &navigation,
        &tr("Search the typed game name"),
        "Return".to_string(),
        Some(&tr("In a Steam search field.")),
    );
    dialog.add(navigation);

    let artwork = adw::ShortcutsSection::new(Some(&tr("Artwork")));
    item(&artwork, &tr("Previous variant"), "Left".to_string(), None);
    item(&artwork, &tr("Next variant"), "Right".to_string(), None);
    item(&artwork, &tr("Zoom in"), shortcut_accel("plus"), None);
    item(&artwork, &tr("Zoom out"), shortcut_accel("minus"), None);
    item(&artwork, &tr("Reset zoom"), shortcut_accel("0"), None);
    item(
        &artwork,
        &tr("Reset zoom (1)"),
        "1".to_string(),
        Some(&tr("Single-key alternative to the standard zoom reset.")),
    );
    if refs.keyboard_sk {
        item(
            &artwork,
            &tr("Reset zoom (Shift++)"),
            "<Shift>plus".to_string(),
            None,
        );
    }
    item(&artwork, &tr("Copy image"), shortcut_accel("c"), None);
    item(
        &artwork,
        &tr("Use previewed variant"),
        "Return".to_string(),
        Some(&tr("In the artwork preview dialog.")),
    );
    dialog.add(artwork);

    crate::present_dialog("shortcuts", dialog.upcast_ref(), &refs.window);
}

/// The banner's own button restarts Steam, so the one fix for a dead debug
/// port is reachable from the library without opening Preferences.
fn cef_banner_for_clicks(refs: Rc<UiRefs>) {
    refs.cef_banner.connect_button_clicked({
        let refs = refs.clone();
        move |_banner| {
            let refs_done = refs.clone();
            let window = refs.window.clone();
            live_status::restart_steam(&refs, &window, move || {
                live_status::refresh_banner(&refs_done);
            });
        }
    });
}

pub(crate) fn install_css() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(
        r#"
        .art-card {
            /* The library card is a button and the picture inside it should own
               the whole 220x330 rectangle. libadwaita already zeroes a card
               button's padding, this keeps that true for any theme. */
            padding: 0;
        }
        .card-scrim {
            background-color: alpha(black, 0.45);
            border-radius: 12px;
        }
        /* The hint keeps the card's own shape readable while the veil is on:
           a translucent pill instead of a solid button, because the whole card
           is the target this pill advertises. */
        .card-hint {
            padding: 7px 14px;
            border-radius: 999px;
            background-color: alpha(white, 0.16);
            box-shadow: inset 0 0 0 1px alpha(white, 0.38);
            color: white;
        }
        .card-hint label {
            font-weight: 600;
        }
        .card-caption label.art-caption-bold {
            font-weight: 700;
        }
        /* The Live artwork expander's state colour belongs to its header row
           only. Colour would otherwise inherit into the warnings and the
           switch inside the expanded list. */
        row.expander.nsg-tone-success > box > list > row.header,
        row.expander.nsg-tone-success > box > box.header {
            color: var(--success-color);
        }
        row.expander.nsg-tone-warning > box > list > row.header,
        row.expander.nsg-tone-warning > box > box.header {
            color: var(--warning-color);
        }
        row.expander.nsg-tone-error > box > list > row.header,
        row.expander.nsg-tone-error > box > box.header {
            color: var(--error-color);
        }
        /* Adwaita tints a FlowBox child with 4 % of currentColor on hover, and
           that child carries padding around the tile. The picture already
           fills the tile, so the tint showed up as a bright frame 3 to 5 px
           outside it, which is the unbalanced edge (the artwork picker is
           the last FlowBox; the library grid is centered row boxes now).
           The veil is the hover effect, so the child stays transparent. */
        flowbox > flowboxchild,
        flowbox > flowboxchild:hover,
        flowbox > flowboxchild:active {
            background-color: transparent;
            border-radius: 12px;
        }
        .card-caption {
            background-image: linear-gradient(to top, alpha(black, 0.92), alpha(black, 0.62) 55%, alpha(black, 0.0));
            border-radius: 0 0 12px 12px;
            padding: 30px 10px 10px 10px;
        }
        .card-caption label {
            color: white;
        }
        /* Adwaita has no style class for a rounded picture, only its internal
           tab thumbnail rule, so artwork wells and previews ask for the radius
           and clip themselves with overflow. */
        .rounded-art {
            border-radius: 12px;
        }
        .picker-current-badge {
            background-color: @accent_bg_color;
            color: @accent_fg_color;
            border-radius: 999px;
            padding: 4px;
            min-width: 18px;
            min-height: 18px;
        }
        /* A chip button over an artwork card (the import review's Choose
           game button): small, accent coloured and readable over any art. */
        .match-chip {
            background-color: @accent_bg_color;
            color: @accent_fg_color;
            border-radius: 999px;
            padding: 2px 10px;
            min-height: 0;
            font-size: smaller;
            font-weight: bold;
        }
        /* Adwaita paints drop targets on buttons, entries and lists, but a
           PreferencesGroup row gets no highlight, so the executable row keeps
           its own. */
        .drop-active {
            outline: 2px solid @accent_color;
            outline-offset: -2px;
            border-radius: 12px;
            background-color: alpha(@accent_bg_color, 0.22);
        }
        .drop-overlay {
            background-color: @window_bg_color;
            border: 2px dashed alpha(@accent_color, 0.85);
            border-radius: 12px;
        }
        /* The artwork viewer follows Bazaar's screenshot page: a black
           full-bleed stage with translucent OSD boxes overlaid on the
           image, so the controls stay readable over any artwork. */
        .view-dark {
            background-color: black;
            color: white;
        }
        .osd-box {
            border-radius: 12px;
            background-color: alpha(black, 0.65);
            padding: 6px;
            min-height: 34px;
            color: white;
        }
        .osd-box button {
            color: white;
        }
        .header-osd box.horizontal:not(.end) {
            background-color: alpha(black, 0.65);
            border-radius: 10px;
        }
        "#,
    );
    // libadwaita's stylesheet outranks the application priority, so the
    // FlowBox child override above has to be installed above it.
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_USER + 50,
    );
}

pub(crate) fn game_card(refs: &Rc<UiRefs>, game: &steam::LibraryGame) -> gtk::Widget {
    let card = art_card::ArtCard::portraited(&game.name, &art_card::edit_label());
    let source = game
        .portrait
        .as_ref()
        .or(game.wide.as_ref())
        .filter(|path| path.is_file());
    let shown = source.is_some_and(|path| card.show_local_path(path));
    if !shown {
        card.show_placeholder(&game.name);
    }
    let game_for_click = game.clone();
    let refs_for_click = refs.clone();
    card.connect_clicked(move || {
        edit_dialog::open_edit_dialog(&refs_for_click, &game_for_click);
    });
    // GTK's own scroll-to-focus aligns the focused card flush with the
    // viewport edge and leaves it a few pixels clipped. Once the card gains
    // focus (click or keyboard, including the return from the edit dialog),
    // scroll it fully into view with a small margin instead.
    let focus_card = card.button();
    let focus_card_for_widget = focus_card.clone();
    let focus = gtk::EventControllerFocus::new();
    focus.connect_enter(move |_| {
        crate::ui_common::reveal_widget_in_scroller(&focus_card_for_widget);
    });
    focus_card.add_controller(focus);
    card.button().upcast()
}

pub(crate) fn refresh_artwork(refs: &Rc<UiRefs>, game: &steam::LibraryGame) {
    let name = game.name.clone();
    let start = tr_args(
        "Refreshing official Steam artwork for {name} …",
        &[("name", &name)],
    );
    toast_in_context(refs, &start);
    let refs = refs.clone();
    let game = game.clone();
    ui_common::run_async(
        move || {
            let messages = nonsteam_core::artwork::ensure_artwork(&game, true);
            let live = if live_artwork::enabled() && nonsteam_core::paths::steam_running() {
                match live_artwork::apply_game(&game) {
                    Ok(applied) if applied > 0 => Some(true),
                    Ok(_) => None,
                    Err(_) => Some(false),
                }
            } else {
                None
            };
            (messages, live)
        },
        move |(messages, live)| {
            let fatal = messages
                .iter()
                .find(|line| {
                    *line == "Steam installation not found" || *line == "No Steam user config found"
                })
                .cloned();
            let failed = messages
                .iter()
                .any(|line| line.contains(": FAIL") || line.ends_with(": no source"));
            let text = if let Some(fatal) = fatal {
                tr(&fatal)
            } else if failed {
                match live {
                    Some(true) => tr(
                        "Official artwork refreshed, but some images couldn't be downloaded. Applied live.",
                    ),
                    Some(false) => tr(
                        "Official artwork refreshed, but some images couldn't be downloaded. Restart Steam to apply.",
                    ),
                    None => {
                        tr("Official artwork refreshed, but some images couldn't be downloaded.")
                    }
                }
            } else {
                match live {
                    Some(true) => tr("Official artwork refreshed live"),
                    Some(false) => {
                        tr("Official artwork refreshed. Live apply failed; restart Steam.")
                    }
                    None => tr("Official artwork refreshed"),
                }
            };
            toast_in_context(&refs, &text);
            library::refresh(&refs);
        },
    );
}

#[cfg(test)]
mod shortcut_tests {
    use super::shortcut_accel;

    /// GTK 4 turned `<Primary>` into an alias for `<Control>`, so the macOS
    /// Command key only works through `<Meta>`. Parsing the accelerator needs a
    /// running GTK, so this pins the strings the platform branches produce.
    #[test]
    fn accelerator_uses_the_platform_primary_modifier() {
        #[cfg(target_os = "macos")]
        assert_eq!(shortcut_accel("n"), "<Meta>n");
        #[cfg(not(target_os = "macos"))]
        assert_eq!(shortcut_accel("n"), "<Control>n");
    }

    #[test]
    fn shortcuts_dialog_and_actions_share_the_modifier() {
        // The stock shortcuts dialog renders the same accelerator string the
        // action is registered with, which is what keeps the two in sync.
        let accel = shortcut_accel("n");
        assert!(accel.ends_with('n'));
        #[cfg(target_os = "macos")]
        assert!(accel.starts_with("<Meta>"));
        #[cfg(not(target_os = "macos"))]
        assert!(accel.starts_with("<Control>"));
    }
}
