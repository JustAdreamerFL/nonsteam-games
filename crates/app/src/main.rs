use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{paths, steam};

const APP_ID: &str = "io.github.justadreamerfl.NonSteamGamesRs";

mod add_dialog;
mod update;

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
        .title("nonsteam games")
        .default_width(1000)
        .default_height(760)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let add = gtk::Button::from_icon_name("list-add-symbolic");
    add.set_tooltip_text(Some("Add a non-Steam game"));
    add.add_css_class("suggested-action");
    header.pack_end(&add);
    toolbar.add_top_bar(&header);

    let grid = gtk::Grid::builder()
        .column_homogeneous(true)
        .column_spacing(18)
        .row_spacing(18)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .valign(gtk::Align::Start)
        .build();

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&grid)
        .build();
    toolbar.set_content(Some(&scrolled));
    window.set_content(Some(&toolbar));

    refresh_library(&grid);

    let window_for_add = window.clone();
    let grid_for_add = grid.clone();
    add.connect_clicked(move |_| add_dialog::open_add_dialog(&window_for_add, &grid_for_add));

    window.present();

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_OPEN_ADD").is_some() {
        let window = window.clone();
        let grid = grid.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            let initial = std::env::var_os("NONSTEAM_TEST_ADD_EXE").map(std::path::PathBuf::from);
            add_dialog::open_add_dialog_with(&window, &grid, initial);
        });
    }
}

fn install_css() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_data(
        r#"
        .game-card {
            padding: 0;
            border-radius: 12px;
        }
        .game-card > box {
            border-radius: 12px;
        }
        .game-card picture,
        .game-card image {
            border-radius: 12px 12px 0 0;
        }
        .game-card label {
            padding: 8px 10px 10px 10px;
        }
        .empty-cover {
            background: alpha(currentColor, 0.08);
        }
        .preview-art {
            background: alpha(currentColor, 0.06);
            border-radius: 10px;
        }
        "#,
    );
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

pub(crate) fn refresh_library(grid: &gtk::Grid) {
    while let Some(child) = grid.first_child() {
        grid.remove(&child);
    }
    let Some(root) = paths::steam_root() else {
        let label = gtk::Label::new(Some("Steam installation not found"));
        label.add_css_class("dim-label");
        label.set_halign(gtk::Align::Center);
        label.set_valign(gtk::Align::Center);
        grid.attach(&label, 0, 0, 4, 1);
        return;
    };
    let games = steam::list_games(&root, None).unwrap_or_default();
    if games.is_empty() {
        let label = gtk::Label::new(Some("No non-Steam games yet"));
        label.add_css_class("dim-label");
        label.set_halign(gtk::Align::Center);
        label.set_valign(gtk::Align::Center);
        grid.attach(&label, 0, 0, 4, 1);
        return;
    }
    for (index, game) in games.iter().enumerate() {
        let card = game_card(game);
        grid.attach(&card, (index % 4) as i32, (index / 4) as i32, 1, 1);
    }
}

fn game_card(game: &steam::LibraryGame) -> gtk::Button {
    let card = gtk::Button::new();
    card.add_css_class("card");
    card.add_css_class("game-card");
    card.set_size_request(210, 330);
    card.set_valign(gtk::Align::Start);
    card.set_tooltip_text(Some(&game.exe));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.set_overflow(gtk::Overflow::Hidden);
    content.set_valign(gtk::Align::Start);

    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Cover);
    picture.set_vexpand(false);
    picture.set_size_request(210, 295);
    if let Some(path) = &game.portrait
        && let Ok(texture) = gtk::gdk::Texture::from_file(&gio::File::for_path(path))
    {
        picture.set_paintable(Some(&texture));
    } else {
        picture.set_paintable(None::<&gtk::gdk::Paintable>);
        picture.add_css_class("empty-cover");
    }
    content.append(&picture);

    let label = gtk::Label::new(Some(&game.name));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_margin_top(8);
    label.set_margin_bottom(8);
    label.set_margin_start(8);
    label.set_margin_end(8);
    label.set_xalign(0.0);
    label.add_css_class("heading");
    content.append(&label);

    card.set_child(Some(&content));
    card
}
