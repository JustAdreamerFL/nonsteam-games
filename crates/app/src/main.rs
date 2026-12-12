use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
#[cfg(debug_assertions)]
use nonsteam_core::paths;
use nonsteam_core::{live_artwork, sgdb, steam};

use std::cell::RefCell;
use std::rc::Rc;
#[cfg(debug_assertions)]
use std::time::Duration;

mod add_dialog;
mod add_search;
mod artwork_ui;
mod edit_dialog;
mod i18n;
mod image_cache;
mod library;
mod live_status;
mod preferences_dialog;
mod setup_dialog;
mod tilt_picture;
mod ui_common;
mod update;

use i18n::{tr, tr_args};

const APP_ID: &str = "io.github.justadreamerfl.NonSteamGamesRs";
const UI_PREFIX: &str = "/io/github/justadreamerfl/NonSteamGamesRs/ui";
const ICONS_PREFIX: &str = "/io/github/justadreamerfl/NonSteamGamesRs/icons";
const APP_ICON: &str = "nonsteam-games";
pub(crate) const APP_ICON_MARK: &str = "nonsteam-games-mark";

#[derive(Clone)]
pub(crate) struct UiRefs {
    pub window: adw::ApplicationWindow,
    pub flow: gtk::FlowBox,
    pub toast: adw::ToastOverlay,
    pub menu_button: gtk::MenuButton,
    pub scroller: gtk::ScrolledWindow,
    pub empty_page: adw::StatusPage,
    pub empty_button: gtk::Button,
    pub cef_banner: adw::Banner,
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
/// Command key has to be addressed as `<Meta>` explicitly. Accelerators and
/// the labels in the shortcuts dialog both come from here, so they can never
/// disagree.
#[cfg(target_os = "macos")]
const SHORTCUT_MODIFIER: &str = "<Meta>";
#[cfg(not(target_os = "macos"))]
const SHORTCUT_MODIFIER: &str = "<Control>";

#[cfg(target_os = "macos")]
const SHORTCUT_MODIFIER_LABEL: &str = "⌘";
#[cfg(not(target_os = "macos"))]
const SHORTCUT_MODIFIER_LABEL: &str = "Ctrl+";

/// Accelerator for an action, e.g. `shortcut_accel("n")` -> `<Meta>n` on macOS
/// and `<Control>n` elsewhere.
fn shortcut_accel(key: &str) -> String {
    format!("{SHORTCUT_MODIFIER}{key}")
}

/// How that same accelerator is spelled for a person, e.g. `⌘N` or `Ctrl+N`.
fn shortcut_label(key: &str) -> String {
    format!("{SHORTCUT_MODIFIER_LABEL}{key}")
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

/// Debug aid: the kinds on the stack, oldest first.
fn dialog_stack_kinds() -> String {
    DIALOG_STACK.with(|stack| {
        stack
            .borrow()
            .iter()
            .map(|entry| entry.kind.unwrap_or("alert"))
            .collect::<Vec<_>>()
            .join(",")
    })
}

fn close_trace_enabled() -> bool {
    std::env::var_os("NONSTEAM_TRACE_CLOSE").is_some()
}

/// Close the topmost dialog, or run `fallback` when nothing is open.
///
/// Shared by the `win.close-window` action and the capture-phase shortcut
/// below, because macOS does not deliver Cmd+W to the action accelerators.
fn close_step(fallback: impl FnOnce()) {
    let before = dialog_stack_kinds();
    let closed_dialog = close_top_dialog();
    if close_trace_enabled() {
        eprintln!(
            "[close] stack_before=[{before}] closed_dialog={closed_dialog} stack_after=[{}]",
            dialog_stack_kinds()
        );
    }
    if !closed_dialog {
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

/// Debug aid: log every key that reaches this surface.
#[cfg(debug_assertions)]
fn install_key_trace(widget: &impl IsA<gtk::Widget>) {
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(|_, key, _code, state| {
        eprintln!("[keys] keyval={key:?} state={state:?}");
        glib::Propagation::Proceed
    });
    widget.add_controller(keys);
}

const HOVER_OPACITY: f64 = 0.86;
const HOVER_ANIMATION_MS: u32 = 140;

/// Fade a card artwork to `to` from wherever it is now, so leaving mid-fade
/// continues from the current frame instead of jumping back to full opacity.
fn animate_card_opacity(widget: &gtk::Widget, to: f64) {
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
                println!(
                    "DIALOG-METRICS t_ms={} sample={samples} title={title:?} w={} h={} content_w={} content_h={} follows={} child_natural_h={natural} child_w={child_w} child_h={child_h}",
                    glib::monotonic_time() / 1000,
                    dialog.width(),
                    dialog.height(),
                    dialog.content_width(),
                    dialog.content_height(),
                    dialog.follows_content_size()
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
    push_dialog(Some(kind), dialog);
    arm_dialog_shortcuts(dialog);
    dialog.present(Some(parent));
    true
}

/// Record a dialog so `Ctrl+W` can find and close it. Call right before
/// presenting it, after the dialog is fully built. Alerts call this directly:
/// they are already modal to their parent and need no click guard.
pub(crate) fn track_dialog(dialog: &adw::Dialog) {
    push_dialog(None, dialog);
    arm_dialog_shortcuts(dialog);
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
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TRACE_KEYS").is_some() {
        install_key_trace(&content);
    }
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
    update::check_for_updates();
    let app_id = if std::env::var_os("NONSTEAM_DEV").is_some() {
        format!("{APP_ID}.Devel")
    } else {
        APP_ID.to_string()
    };
    let app = adw::Application::builder().application_id(app_id).build();
    app.connect_activate(build_ui);
    app.run()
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
    let flow: gtk::FlowBox = builder.object("flow").expect("library flow");
    let scroller: gtk::ScrolledWindow = builder.object("scroller").expect("library scroller");
    let empty_page: adw::StatusPage = builder.object("empty_page").expect("empty state");
    let empty_button: gtk::Button = builder
        .object("empty_add_button")
        .expect("empty state add button");
    let window_title: adw::WindowTitle = builder.object("window_title").expect("window title");
    let cef_banner: adw::Banner = builder.object("cef_banner").expect("cef banner");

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

    let refs = Rc::new(UiRefs {
        window: window.clone(),
        flow,
        toast,
        menu_button,
        scroller,
        empty_page,
        empty_button: empty_button.clone(),
        cef_banner,
    });

    library::refresh(&refs);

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
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TRACE_KEYS").is_some() {
        install_key_trace(&window);
    }

    let preferences_action = gio::SimpleAction::new("preferences", None);
    preferences_action.connect_activate({
        let refs = refs.clone();
        move |_, _| preferences_dialog::open_preferences_dialog(&refs)
    });
    window.add_action(&preferences_action);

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
        ("win.close-window", shortcut_accel("w")),
        ("app.quit", shortcut_accel("q")),
    ] {
        app.set_accels_for_action(action, &[accelerator.as_str()]);
    }

    #[cfg(debug_assertions)]
    if let Ok(size) = std::env::var("NONSTEAM_TEST_WINDOW_SIZE")
        && let Some((width, height)) = size.split_once('x')
        && let (Ok(width), Ok(height)) = (width.parse::<i32>(), height.parse::<i32>())
    {
        window.set_default_size(width, height);
    }

    cef_banner_for_clicks(refs.clone());

    window.present();
    live_status::start_banner_watch(&refs);

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_EDIT").is_some() {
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

    // Opens and closes the Add dialog on a timer, so dialog presentation cost
    // can be measured repeatably with GDK_DEBUG=frames.
    #[cfg(debug_assertions)]
    if let Ok(cycles) = std::env::var("NONSTEAM_TEST_DIALOG_CYCLE")
        && let Ok(cycles) = cycles.parse::<u32>()
    {
        let refs = refs.clone();
        let step = std::rc::Rc::new(std::cell::Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(1200), move || {
            let current = step.get();
            if current >= cycles * 2 {
                return glib::ControlFlow::Break;
            }
            if current % 2 == 0 {
                add_dialog::open_add_dialog(&refs);
            } else {
                close_top_dialog();
            }
            step.set(current + 1);
            glib::ControlFlow::Continue
        });
    }

    // Exercises the close-window action the way the accelerator would, so the
    // stack logic can be checked on a platform without a way to send keys.
    #[cfg(debug_assertions)]
    if let Ok(ms) = std::env::var("NONSTEAM_TEST_CLOSE_AFTER")
        && let Ok(ms) = ms.parse::<u64>()
    {
        let window = window.clone();
        let app = app.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || {
            let active = app.active_window().and_then(|window| window.title());
            eprintln!(
                "[close-test] before: stack=[{}] active_window={:?}",
                dialog_stack_kinds(),
                active.map(|title| title.to_string())
            );
            let _ = gtk::prelude::WidgetExt::activate_action(&window, "win.close-window", None);
            let window = window.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || {
                eprintln!(
                    "[close-test] after first: stack=[{}] window_visible={}",
                    dialog_stack_kinds(),
                    window.is_visible()
                );
                let _ = gtk::prelude::WidgetExt::activate_action(&window, "win.close-window", None);
                eprintln!(
                    "[close-test] after second: stack=[{}] window_visible={}",
                    dialog_stack_kinds(),
                    window.is_visible()
                );
            });
        });
    }

    if !sgdb::has_key() && !sgdb::setup_dismissed() {
        let refs = refs.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            setup_dialog::open_setup_dialog(&refs);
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
        && let Some(game) = steam::list_games(&root, None).unwrap_or_default().first()
    {
        let refs = refs.clone();
        let game = game.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            edit_dialog::open_edit_dialog(&refs, &game);
        });
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_SETUP").is_some() {
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            setup_dialog::open_setup_dialog(&refs);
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
        glib::timeout_add_seconds_local_once(1, move || {
            preferences_dialog::open_preferences_dialog(&refs);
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
    app_section.append(Some(&tr("Refresh library")), Some("win.refresh"));
    app_section.append(Some(&tr("Keyboard Shortcuts")), Some("win.shortcuts"));
    menu.append_section(None, &app_section);

    let system_section = gio::Menu::new();
    system_section.append(Some(&tr("About nonsteam games")), Some("win.about"));
    system_section.append(Some(&tr("Quit")), Some("app.quit"));
    menu.append_section(None, &system_section);
    menu
}

/// The stock `Adw.AboutDialog` cannot carry this dialog's content: it builds its
/// own page and only accepts links, credit lists and debug info, so the
/// versions and the dependency list have nowhere to go.
///
/// Rather than fall back to a plain preferences page, this mirrors
/// `src/adw-about-dialog.ui` from libadwaita 1.10 widget for widget: app icon
/// at 128px, name in `title-1`, developer name, a version pill that copies on
/// click, groups of rows, and a Legal subpage on a navigation view. The
/// spacing comes from libadwaita's own `dialog.about` rules, which key off
/// exactly this tree (`main-page > viewport > clamp > box`), so the layout must
/// not be flattened or given ad-hoc spacing.
fn show_about(refs: &UiRefs) {
    let dialog = adw::Dialog::builder()
        .title(tr("About nonsteam games"))
        .content_width(360)
        .width_request(360)
        .height_request(200)
        .build();
    dialog.add_css_class("about");

    let toast_overlay = adw::ToastOverlay::new();
    let navigation = adw::NavigationView::new();
    toast_overlay.set_child(Some(&navigation));
    dialog.set_child(Some(&toast_overlay));

    let (main_page, name_label, scroller, title_revealer) =
        about_main_page(&toast_overlay, &navigation);
    navigation.add(&main_page);
    navigation.add(&about_details_page());
    navigation.add(&about_legal_page());

    // The header carries no title while the hero is on screen and picks up the
    // app name once it scrolls out of view, the same check the stock dialog
    // makes on the name label's bounds.
    let update_title: Rc<dyn Fn()> = {
        let revealer = title_revealer.clone();
        let name = name_label.clone();
        let scroller = scroller.clone();
        let navigation = navigation.clone();
        let main_page = main_page.clone();
        Rc::new(move || {
            let at_root = navigation
                .visible_page()
                .map(|page| page == main_page)
                .unwrap_or(false);
            let scrolled_away = name
                .compute_bounds(&scroller)
                .map(|bounds| bounds.y() + bounds.height() < 0.0)
                .unwrap_or(false);
            revealer.set_reveal_child(at_root && scrolled_away);
        })
    };
    {
        let update_title = update_title.clone();
        scroller
            .vadjustment()
            .connect_value_changed(move |_| update_title());
    }
    {
        let update_title = update_title.clone();
        navigation.connect_notify_local(Some("visible-page"), move |_, _| update_title());
    }

    present_dialog("about", dialog.upcast_ref(), &refs.window);

    // AdwDialog measures the natural height of its child and clips whatever
    // does not fit, and a scroller that propagates natural height has no
    // scrollable range at that size, so a short window would cut the rows off.
    // Capping the height to the window hands the leftover to the scroller.
    let fit_height = {
        let dialog = dialog.clone();
        let window = refs.window.clone();
        move || {
            let Some(child) = dialog.child() else {
                return;
            };
            let natural = child
                .measure(gtk::Orientation::Vertical, dialog.content_width())
                .1;
            let available = (window.height() - 96).max(200);
            dialog.set_content_height(natural.min(available));
        }
    };
    {
        let fit_height = fit_height.clone();
        glib::idle_add_local_once(move || fit_height());
    }
    {
        let fit_height = fit_height.clone();
        refs.window
            .connect_notify_local(Some("maximized"), move |_, _| fit_height());
    }

    // Drives the subpage and the scrolled header for screenshot checks.
    #[cfg(debug_assertions)]
    if let Ok(action) = std::env::var("NONSTEAM_TEST_ABOUT") {
        let navigation = navigation.clone();
        let scroller = scroller.clone();
        glib::timeout_add_seconds_local_once(2, move || match action.as_str() {
            "details" => navigation.push_by_tag("details"),
            "legal" => navigation.push_by_tag("legal"),
            "scroll" => {
                let adjustment = scroller.vadjustment();
                glib::timeout_add_local_once(Duration::from_millis(600), move || {
                    adjustment.set_value(adjustment.upper() - adjustment.page_size());
                });
            }
            _ => {}
        });
    }
}

fn about_main_page(
    toast_overlay: &adw::ToastOverlay,
    navigation: &adw::NavigationView,
) -> (
    adw::NavigationPage,
    gtk::Label,
    gtk::ScrolledWindow,
    gtk::Revealer,
) {
    let hero = gtk::Box::new(gtk::Orientation::Vertical, 0);

    // libadwaita tags this image `icon-dropshadow`, but 1.10 has no rule for
    // that class, so adding it here would only be noise.
    let icon = gtk::Image::from_icon_name(APP_ICON);
    icon.set_pixel_size(128);
    icon.set_accessible_role(gtk::AccessibleRole::Presentation);
    hero.append(&icon);

    // The application name is a brand, not UI text, so it stays untranslated.
    let name_label = gtk::Label::new(Some("nonsteam games"));
    name_label.set_wrap(true);
    name_label.set_justify(gtk::Justification::Center);
    name_label.add_css_class("title-1");
    hero.append(&name_label);

    let developer = gtk::Label::new(Some("JustAdreamerFL"));
    developer.set_wrap(true);
    developer.set_justify(gtk::Justification::Center);
    hero.append(&developer);

    let version = gtk::Button::with_label(env!("CARGO_PKG_VERSION"));
    version.set_halign(gtk::Align::Center);
    version.set_can_shrink(true);
    version.add_css_class("app-version");
    version.set_tooltip_text(Some(&tr("Copy version")));
    {
        let toast_overlay = toast_overlay.clone();
        version.connect_clicked(move |_| {
            if let Some(display) = gtk::gdk::Display::default() {
                display.clipboard().set_text(env!("CARGO_PKG_VERSION"));
                toast_overlay.add_toast(adw::Toast::new(&tr("Copied to clipboard")));
            }
        });
    }
    hero.append(&version);

    let groups = gtk::Box::new(gtk::Orientation::Vertical, 0);
    groups.append(&about_links_group(navigation));
    hero.append(&groups);

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&adw::Clamp::builder().child(&hero).build())
        .build();
    scroller.add_css_class("main-page");

    let header = adw::HeaderBar::new();
    let title_revealer = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::FadeSlideUp)
        .valign(gtk::Align::Center)
        .child(&adw::WindowTitle::new("nonsteam games", ""))
        .build();
    header.set_title_widget(Some(&title_revealer));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scroller));

    let page = adw::NavigationPage::builder()
        .title(tr("About nonsteam games"))
        .child(&toolbar)
        .build();
    (page, name_label, scroller, title_revealer)
}

fn built_group() -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(tr("Built with"))
        .build();
    group.add(&info_row(
        tr("libadwaita"),
        &format!(
            "{}.{}.{}",
            adw::major_version(),
            adw::minor_version(),
            adw::micro_version()
        ),
    ));
    group.add(&info_row(
        tr("GTK"),
        &format!(
            "{}.{}.{}",
            gtk::major_version(),
            gtk::minor_version(),
            gtk::micro_version()
        ),
    ));
    if let Some(runtime) = flatpak_runtime() {
        group.add(&info_row(tr("Flatpak runtime"), &runtime));
    }
    let rust = env!("NONSTEAM_BUILD_RUST");
    if !rust.is_empty() {
        group.add(&info_row(tr("Rust"), rust));
    }
    group.add(&build_row());
    group
}

fn libraries_group() -> Option<adw::PreferencesGroup> {
    let libraries: Vec<(&str, &str)> = env!("NONSTEAM_LIBRARIES")
        .split('|')
        .filter_map(|entry| entry.split_once('='))
        .collect();
    if libraries.is_empty() {
        return None;
    }

    let group = adw::PreferencesGroup::builder()
        .title(tr("Libraries"))
        .build();
    let expander = adw::ExpanderRow::builder()
        .title(tr("Direct dependencies"))
        .subtitle(tr_args(
            "{count} libraries",
            &[("count", &libraries.len().to_string())],
        ))
        .build();
    for (name, version) in libraries {
        expander.add_row(&version_row(name, version));
    }
    group.add(&expander);
    Some(group)
}

fn about_links_group(navigation: &adw::NavigationView) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    group.add(&about_page_row(tr("Build details"), "details", navigation));
    group.add(&link_row(
        tr("Website"),
        "https://github.com/JustAdreamerFL/nonsteam-games",
    ));
    group.add(&link_row(
        tr("Report an issue"),
        "https://github.com/JustAdreamerFL/nonsteam-games/issues",
    ));
    group.add(&about_page_row(tr("Legal"), "legal", navigation));
    group
}

/// A row that pushes one of the dialog's subpages, with the chevron the stock
/// about dialog puts on its Details, Legal and Credits rows.
fn about_page_row(
    title: String,
    tag: &'static str,
    navigation: &adw::NavigationView,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(&title)
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let navigation = navigation.clone();
    row.connect_activated(move |_| navigation.push_by_tag(tag));
    row
}

/// The stock dialog pushes a Details page for the free-form app information it
/// cannot fit on the root page. The build stack and the dependency list are
/// this dialog's equivalent, and keeping them here is what lets the root page
/// stay short enough to fit a window without clipping.
fn about_details_page() -> adw::NavigationPage {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&built_group());
    if let Some(libraries) = libraries_group() {
        body.append(&libraries);
    }

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&adw::Clamp::builder().child(&body).build())
        .build();
    scroller.add_css_class("subpage");

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scroller));

    adw::NavigationPage::builder()
        .title(tr("Build details"))
        .tag("details")
        .child(&toolbar)
        .build()
}

/// The Legal subpage follows the stock dialog's legal page: a single body
/// label holding the copyright line and the license, selectable and wrapped,
/// inside a `subpage` scroller so libadwaita supplies the margins.
fn about_legal_page() -> adw::NavigationPage {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let label = gtk::Label::new(None);
    label.set_markup(
        "© 2026 JustAdreamerFL\n\n<a href=\"https://www.gnu.org/licenses/old-licenses/gpl-2.0.html\">GPL-2.0-only</a>",
    );
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_xalign(0.0);
    label.set_selectable(true);
    label.add_css_class("body");
    label.connect_activate_link(|_, uri| {
        let launcher = gtk::UriLauncher::new(uri);
        launcher.launch(None::<&gtk::Window>, None::<&gio::Cancellable>, |_| {});
        glib::Propagation::Stop
    });
    body.append(&label);

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&adw::Clamp::builder().child(&body).build())
        .build();
    scroller.add_css_class("subpage");

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scroller));

    adw::NavigationPage::builder()
        .title(tr("Legal"))
        .tag("legal")
        .child(&toolbar)
        .build()
}

fn info_row(title: String, value: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(&title)
        .subtitle(value)
        .build()
}

fn version_row(name: &str, version: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(name).build();
    let label = gtk::Label::new(Some(version));
    label.add_css_class("dim-label");
    label.set_selectable(true);
    row.add_suffix(&label);
    row
}

fn build_row() -> adw::ActionRow {
    let local = env!("NONSTEAM_BUILD_LOCAL") == "1";
    let subtitle = if local {
        tr("Local build")
    } else {
        let commit = env!("NONSTEAM_BUILD_COMMIT");
        let tag = env!("NONSTEAM_BUILD_TAG");
        let date = env!("NONSTEAM_BUILD_DATE");
        let mut text = if tag.is_empty() {
            format!("commit {commit}")
        } else {
            format!("{tag} · commit {commit}")
        };
        if !date.is_empty() {
            text.push_str(" · ");
            text.push_str(date);
        }
        text
    };
    adw::ActionRow::builder()
        .title(tr("Build"))
        .subtitle(&subtitle)
        .build()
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

fn link_row(title: String, uri: &'static str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(&title)
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
    row.connect_activated(move |_| {
        let launcher = gtk::UriLauncher::new(uri);
        launcher.launch(None::<&gtk::Window>, None::<&gio::Cancellable>, |_| {});
    });
    row
}

fn show_shortcuts(refs: &UiRefs) {
    let builder = ui_builder("shortcuts");
    let dialog: adw::PreferencesDialog = builder
        .object("shortcuts_dialog")
        .expect("shortcuts dialog");
    let general: adw::PreferencesGroup = builder.object("general_group").expect("general group");
    let artwork: adw::PreferencesGroup = builder.object("artwork_group").expect("artwork group");

    dialog.set_title(&tr("Keyboard Shortcuts"));
    dialog.set_content_width(560);
    general.set_title(&tr("General"));
    artwork.set_title(&tr("Artwork"));

    for (title, key) in [
        (tr("Add Game…"), "N"),
        (tr("Refresh library"), "R"),
        (tr("Keyboard Shortcuts…"), "?"),
        (tr("Preferences"), ","),
        (tr("Close window"), "W"),
        (tr("Quit"), "Q"),
    ] {
        shortcut_row(&general, &title, &shortcut_label(key));
    }
    for (title, accel) in [
        (tr("Previous / next variant"), String::from("← / →")),
        (
            tr("Zoom in / out / reset"),
            format!(
                "{} / {} / {}",
                shortcut_label("+"),
                shortcut_label("-"),
                shortcut_label("0")
            ),
        ),
        (tr("Close dialog"), format!("Esc / {}", shortcut_label("W"))),
    ] {
        shortcut_row(&artwork, &title, &accel);
    }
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

fn shortcut_row(group: &adw::PreferencesGroup, title: &str, accel: &str) {
    let row = adw::ActionRow::builder().title(title).build();
    let label = gtk::Label::new(Some(accel));
    label.add_css_class("dim-label");
    row.add_suffix(&label);
    group.add(&row);
}

pub(crate) fn install_css() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(
        r#"
        .card-caption {
            background-image: linear-gradient(to top, alpha(black, 0.92), alpha(black, 0.62) 55%, alpha(black, 0.0));
            border-radius: 0 0 12px 12px;
            padding: 30px 10px 10px 10px;
        }
        .card-caption label {
            color: white;
            font-weight: 600;
        }
        /* Adwaita has no style class for a rounded picture, only its internal
           tab thumbnail rule, so artwork wells and previews ask for the radius
           and clip themselves with overflow. */
        .rounded-art {
            border-radius: 12px;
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
            background-color: alpha(@window_bg_color, 0.97);
            border: 2px dashed alpha(@accent_color, 0.85);
            border-radius: 12px;
        }
        "#,
    );
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

pub(crate) fn game_card(refs: &Rc<UiRefs>, game: &steam::LibraryGame) -> gtk::Widget {
    let builder = ui_builder("card");
    let card: gtk::Button = builder.object("card").expect("library card");
    let art_slot: gtk::Box = builder.object("art_slot").expect("card art slot");
    let caption: gtk::Label = builder.object("caption_label").expect("card caption");
    card.set_tooltip_text(Some(&game.name));
    caption.set_label(&game.name);

    let source = game
        .portrait
        .as_ref()
        .or(game.wide.as_ref())
        .filter(|path| path.is_file());
    let mut tilt_widget: Option<crate::tilt_picture::TiltPicture> = None;
    if let Some(path) = source {
        let tilt = crate::tilt_picture::TiltPicture::new();
        tilt.set_size_request(220, 330);
        tilt.set_hexpand(true);
        tilt.set_vexpand(true);
        if let Some(texture) = ui_common::load_local_texture(path) {
            tilt.set_texture(Some(&texture));
        }
        art_slot.append(&tilt);
        tilt_widget = Some(tilt);
    } else {
        let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 8);
        placeholder.set_valign(gtk::Align::Center);
        placeholder.set_halign(gtk::Align::Center);
        placeholder.set_hexpand(true);
        placeholder.set_vexpand(true);
        let icon = gtk::Image::from_icon_name("image-missing-symbolic");
        icon.set_pixel_size(48);
        icon.add_css_class("dim-label");
        placeholder.append(&icon);
        let initials = gtk::Label::new(Some(&initials(&game.name)));
        initials.add_css_class("title-2");
        initials.add_css_class("dim-label");
        placeholder.append(&initials);
        art_slot.append(&placeholder);
    }

    if let Some(tilt) = tilt_widget {
        // Hover is opacity only: the card keeps its exact 220x330 bounds, so it
        // can never spill into a neighbour or clip the portrait corners.
        let motion = gtk::EventControllerMotion::new();
        let picture_for_enter = tilt.clone();
        motion.connect_enter(move |_, _, _| {
            animate_card_opacity(picture_for_enter.upcast_ref(), HOVER_OPACITY);
        });
        let picture_for_leave = tilt.clone();
        motion.connect_leave(move |_| {
            animate_card_opacity(picture_for_leave.upcast_ref(), 1.0);
        });
        card.add_controller(motion);
    }

    let game_for_click = game.clone();
    let refs_for_click = refs.clone();
    card.connect_clicked(move |_| {
        edit_dialog::open_edit_dialog(&refs_for_click, &game_for_click);
    });

    let long_press = gtk::GestureLongPress::new();
    let game_for_press = game.clone();
    let refs_for_press = refs.clone();
    long_press.connect_pressed(move |_, _, _| {
        refresh_artwork(&refs_for_press, &game_for_press, None);
    });
    card.add_controller(long_press);
    card.upcast()
}

fn initials(name: &str) -> String {
    let text = name
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .collect::<String>()
        .to_uppercase();
    if text.is_empty() {
        "?".to_string()
    } else {
        text
    }
}

pub(crate) fn refresh_artwork(
    refs: &Rc<UiRefs>,
    game: &steam::LibraryGame,
    dialog_toast: Option<&adw::ToastOverlay>,
) {
    let name = game.name.clone();
    let start = tr_args(
        "Refreshing official Steam artwork for {name} …",
        &[("name", &name)],
    );
    match dialog_toast {
        Some(overlay) => overlay.add_toast(adw::Toast::new(&start)),
        None => ui_common::toast(&refs.toast, &start),
    }
    let dialog_toast = dialog_toast.cloned();
    let refs = refs.clone();
    let game = game.clone();
    ui_common::run_async(
        move || {
            let messages = nonsteam_core::artwork::ensure_artwork(&game, true);
            let live = if live_artwork::enabled() {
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
            let text = if messages.is_empty() {
                match live {
                    Some(true) => tr("Official artwork refreshed live"),
                    Some(false) => {
                        tr("Official artwork refreshed. Live apply failed; restart Steam.")
                    }
                    None => tr("Official artwork refreshed"),
                }
            } else {
                let mut text = messages.join(", ");
                if live == Some(true) {
                    text.push(',');
                    text.push(' ');
                    text.push_str(&tr("applied live"));
                } else if live == Some(false) {
                    text.push(',');
                    text.push(' ');
                    text.push_str(&tr("restart Steam to apply"));
                }
                text
            };
            match &dialog_toast {
                Some(overlay) => overlay.add_toast(adw::Toast::new(&text)),
                None => ui_common::toast(&refs.toast, &text),
            }
            library::refresh(&refs);
        },
    );
}

#[cfg(test)]
mod shortcut_tests {
    use super::{shortcut_accel, shortcut_label};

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
    fn labels_match_the_accelerator_modifier() {
        #[cfg(target_os = "macos")]
        assert_eq!(shortcut_label("N"), "⌘N");
        #[cfg(not(target_os = "macos"))]
        assert_eq!(shortcut_label("N"), "Ctrl+N");
    }
}
