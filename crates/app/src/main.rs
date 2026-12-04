use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
#[cfg(debug_assertions)]
use nonsteam_core::paths;
use nonsteam_core::{sgdb, steam};

use std::rc::Rc;

mod add_dialog;
mod artwork_ui;
mod edit_dialog;
mod i18n;
mod image_cache;
mod library;
mod preferences_dialog;
mod setup_dialog;
mod tilt_picture;
mod ui_common;
mod update;

use i18n::{tr, tr_args};

const APP_ID: &str = "io.github.justadreamerfl.NonSteamGamesRs";

#[derive(Clone)]
pub(crate) struct UiRefs {
    pub window: adw::ApplicationWindow,
    pub grid: gtk::Grid,
    pub toast: adw::ToastOverlay,
    pub menu_button: gtk::MenuButton,
}

fn main() -> glib::ExitCode {
    update::check_for_updates();
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}

fn build_ui(app: &adw::Application) {
    install_css();
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(tr("Non-Steam games"))
        .default_width(1000)
        .default_height(760)
        .build();
    window.set_size_request(680, 520);

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let window_title = adw::WindowTitle::new(&tr("Non-Steam games"), "");

    let add = gtk::Button::from_icon_name("list-add-symbolic");
    add.set_tooltip_text(Some(&tr("Add a non-Steam game")));
    add.set_accessible_role(gtk::AccessibleRole::Button);
    header.pack_start(&add);

    let menu_button = gtk::MenuButton::new();
    menu_button.set_icon_name("open-menu-symbolic");
    menu_button.set_tooltip_text(Some(&tr("Main menu")));
    menu_button.set_menu_model(Some(&build_menu()));
    header.pack_end(&menu_button);
    header.set_title_widget(Some(&window_title));
    toolbar.add_top_bar(&header);

    let grid = gtk::Grid::builder()
        .column_homogeneous(false)
        .halign(gtk::Align::Center)
        .column_spacing(12)
        .row_spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .valign(gtk::Align::Start)
        .build();

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&grid)
        .build();

    let toast = adw::ToastOverlay::new();
    toast.set_child(Some(&scrolled));
    toolbar.set_content(Some(&toast));
    window.set_content(Some(&toolbar));

    let refs = Rc::new(UiRefs {
        window: window.clone(),
        grid: grid.clone(),
        toast: toast.clone(),
        menu_button: menu_button.clone(),
    });

    library::refresh(&refs);

    add.connect_clicked({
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

    let sgdb_action = gio::SimpleAction::new("sgdb-setup", None);
    sgdb_action.connect_activate({
        let refs = refs.clone();
        move |_, _| {
            if sgdb::has_key() {
                ui_common::toast(&refs.toast, &tr("SteamGridDB API key is already set."));
            } else {
                setup_dialog::open_setup_dialog(&refs);
            }
        }
    });
    window.add_action(&sgdb_action);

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

    app.set_accels_for_action("win.add-game", &["<Control>n"]);
    app.set_accels_for_action("win.refresh", &["<Control>r"]);
    app.set_accels_for_action("win.shortcuts", &["<Control>question"]);
    app.set_accels_for_action("win.preferences", &["<Control>comma"]);
    app.set_accels_for_action("app.quit", &["<Control>q"]);

    window.present();

    if !sgdb::has_key() && !sgdb::setup_dismissed() {
        let refs = refs.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            setup_dialog::open_setup_dialog(&refs);
        });
    }

    #[cfg(debug_assertions)]
    if let Ok(ms) = std::env::var("NONSTEAM_TEST_EXIT_MS") {
        if let Ok(ms) = ms.parse::<u64>() {
            let app = app.clone();
            glib::timeout_add_seconds_local_once((ms / 1000).max(1) as u32, move || {
                app.quit();
            });
        }
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_EDIT").is_some() {
        if let Some(root) = paths::steam_root() {
            if let Some(game) = steam::list_games(&root, None).unwrap_or_default().first() {
                let refs = refs.clone();
                let game = game.clone();
                glib::timeout_add_seconds_local_once(1, move || {
                    edit_dialog::open_edit_dialog(&refs, &game);
                });
            }
        }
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
        eprintln!("simple dialog presented");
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

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_ADD").is_some() {
        eprintln!("test hook: scheduling add dialog");
        let refs = refs.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            eprintln!("test hook: opening add dialog");
            let initial = std::env::var_os("NONSTEAM_TEST_ADD_EXE").map(std::path::PathBuf::from);
            add_dialog::open_add_dialog_with(&refs, initial);
            eprintln!("test hook: add dialog opened");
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

fn show_about(refs: &UiRefs) {
    let about = adw::AboutDialog::builder()
        .application_name("nonsteam games")
        .application_icon("applications-games-symbolic")
        .developer_name("JustAdreamerFL")
        .developers(["JustAdreamerFL"])
        .version(env!("CARGO_PKG_VERSION"))
        .website("https://github.com/JustAdreamerFL/nonsteam-games")
        .issue_url("https://github.com/JustAdreamerFL/nonsteam-games/issues")
        .license_type(gtk::License::Gpl20)
        .build();
    about.present(Some(&refs.window));
}

fn show_shortcuts(refs: &UiRefs) {
    let dialog = adw::Dialog::builder()
        .title(tr("Keyboard Shortcuts"))
        .content_width(520)
        .content_height(480)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar.add_top_bar(&header);
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title(tr("General"))
        .build();
    for (title, accel) in [
        (tr("Add Game…"), "Ctrl+N"),
        (tr("Refresh library"), "Ctrl+R"),
        (tr("Keyboard Shortcuts…"), "Ctrl+?"),
        (tr("Preferences"), "Ctrl+,"),
        (tr("Quit"), "Ctrl+Q"),
    ] {
        let row = adw::ActionRow::builder().title(title).build();
        let label = gtk::Label::new(Some(accel));
        label.add_css_class("dim-label");
        row.add_suffix(&label);
        group.add(&row);
    }
    page.add(&group);
    let artwork = adw::PreferencesGroup::builder()
        .title(tr("Artwork"))
        .build();
    for (title, accel) in [
        (tr("Previous variant"), "←"),
        (tr("Next variant"), "→"),
        (tr("Zoom in"), "Ctrl++"),
        (tr("Zoom out"), "Ctrl+-"),
        (tr("Reset zoom"), "Ctrl+0"),
        (tr("Close dialog"), "Esc"),
    ] {
        let row = adw::ActionRow::builder().title(title).build();
        let label = gtk::Label::new(Some(accel));
        label.add_css_class("dim-label");
        row.add_suffix(&label);
        artwork.add(&row);
    }
    page.add(&artwork);
    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(&refs.window));
}

pub(crate) fn install_css() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_data(
        r#"
        .library-card {
            padding: 0;
            border-radius: 12px;
            background: none;
            border: none;
            box-shadow: none;
        }
        .library-card:focus {
            outline: 2px solid @accent_color;
            outline-offset: 2px;
        }
        .card-picture {
            border-radius: 12px;
            background: alpha(currentColor, 0.08);
        }
        .card-caption {
            background-image: linear-gradient(to top, alpha(black, 0.92), alpha(black, 0.62) 55%, alpha(black, 0.0));
            border-radius: 0 0 12px 12px;
            padding: 30px 10px 10px 10px;
        }
        .card-caption label {
            color: white;
            font-weight: 600;
        }
        .card-placeholder {
            background: alpha(currentColor, 0.08);
            border-radius: 12px;
        }
        .art-slot {
            padding: 8px;
            border-radius: 12px;
            background: alpha(currentColor, 0.05);
        }
        .art-slot:hover {
            background: alpha(currentColor, 0.10);
        }
        .art-slot.selected {
            outline: 2px solid @accent_color;
        }
        .art-preview {
            background: alpha(currentColor, 0.06);
            border-radius: 10px;
        }
        .logo-art {
            background: alpha(black, 0.65);
        }
        .status-error {
            color: #c01c28;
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
    let card = gtk::Button::new();
    card.add_css_class("flat");
    card.add_css_class("library-card");
    card.set_size_request(220, 330);
    card.set_valign(gtk::Align::Start);
    card.set_has_frame(false);
    card.set_tooltip_text(Some(&game.name));

    let overlay = gtk::Overlay::new();
    overlay.set_overflow(gtk::Overflow::Hidden);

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
        overlay.set_child(Some(&tilt));
        tilt_widget = Some(tilt);
    } else {
        let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 8);
        placeholder.set_size_request(220, 330);
        placeholder.set_valign(gtk::Align::Center);
        placeholder.set_halign(gtk::Align::Center);
        placeholder.add_css_class("card-placeholder");
        let icon = gtk::Image::from_icon_name("image-missing-symbolic");
        icon.set_pixel_size(48);
        icon.add_css_class("dim-label");
        placeholder.append(&icon);
        let initials = gtk::Label::new(Some(&initials(&game.name)));
        initials.add_css_class("title-2");
        initials.add_css_class("dim-label");
        placeholder.append(&initials);
        overlay.set_child(Some(&placeholder));
    }

    if let Some(tilt) = tilt_widget {
        let motion = gtk::EventControllerMotion::new();
        let tilt_for_motion = tilt.clone();
        motion.connect_motion(move |_, x, y| {
            let width = tilt_for_motion.width().max(1) as f64;
            let height = tilt_for_motion.height().max(1) as f64;
            let nx = (x / width * 2.0 - 1.0).clamp(-1.0, 1.0) as f32;
            let ny = (y / height * 2.0 - 1.0).clamp(-1.0, 1.0) as f32;
            tilt_for_motion.set_tilt(-ny * 6.0, nx * 6.0);
            tilt_for_motion.set_tilt_scale(1.04);
        });
        let tilt_for_leave = tilt.clone();
        motion.connect_leave(move |_| {
            tilt_for_leave.set_tilt(0.0, 0.0);
            tilt_for_leave.set_tilt_scale(1.0);
        });
        card.add_controller(motion);
    }

    let caption = gtk::Box::new(gtk::Orientation::Vertical, 0);
    caption.set_valign(gtk::Align::End);
    caption.set_can_target(false);
    caption.add_css_class("card-caption");
    let label = gtk::Label::new(Some(&game.name));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_xalign(0.0);
    label.set_single_line_mode(true);
    caption.append(&label);
    overlay.add_overlay(&caption);

    card.set_child(Some(&overlay));
    let game_for_click = game.clone();
    let refs_for_click = refs.clone();
    card.connect_clicked(move |_| {
        edit_dialog::open_edit_dialog(&refs_for_click, &game_for_click);
    });

    let long_press = gtk::GestureLongPress::new();
    let game_for_press = game.clone();
    let refs_for_press = refs.clone();
    long_press.connect_pressed(move |_, _, _| {
        refresh_artwork(&refs_for_press, &game_for_press);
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

pub(crate) fn refresh_artwork(refs: &Rc<UiRefs>, game: &steam::LibraryGame) {
    let name = game.name.clone();
    ui_common::toast(
        &refs.toast,
        &tr_args(
            "Refreshing official Steam artwork for {name} …",
            &[("name", &name)],
        ),
    );
    let refs = refs.clone();
    let game = game.clone();
    ui_common::run_async(
        move || nonsteam_core::artwork::ensure_artwork(&game, true),
        move |messages| {
            let text = if messages.is_empty() {
                tr("Official artwork refreshed")
            } else {
                messages.join(", ")
            };
            ui_common::toast(&refs.toast, &text);
            library::refresh(&refs);
        },
    );
}
