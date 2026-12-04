use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use nonsteam_core::{artwork, detection, paths, steam};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use crate::refresh_library;

pub fn open_add_dialog(window: &adw::ApplicationWindow, grid: &gtk::Grid) {
    open_add_dialog_with(window, grid, None);
}

pub fn open_add_dialog_with(
    window: &adw::ApplicationWindow,
    grid: &gtk::Grid,
    initial_path: Option<PathBuf>,
) {
    let dialog = adw::Window::builder()
        .title("Add non-Steam game")
        .transient_for(window)
        .modal(true)
        .default_width(760)
        .default_height(780)
        .build();

    let header = adw::HeaderBar::new();
    let cancel = gtk::Button::with_label("Cancel");
    header.pack_start(&cancel);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
    content.set_margin_top(20);
    content.set_margin_bottom(20);
    content.set_margin_start(24);
    content.set_margin_end(24);

    let path_label = gtk::Label::new(Some("No executable selected"));
    path_label.set_xalign(0.0);
    path_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    path_label.add_css_class("dim-label");

    let choose = gtk::Button::with_label("Choose game executable");
    choose.set_halign(gtk::Align::Start);
    content.append(&choose);
    content.append(&path_label);

    let name_row = gtk::Entry::new();
    name_row.set_placeholder_text(Some("Game name"));
    name_row.set_text("Game");
    content.append(&name_row);

    let search_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = gtk::Button::with_label("Search Steam");
    search_row.append(&search);
    content.append(&search_row);

    let dropdown = gtk::DropDown::from_strings(&["Search to find a match"]);
    dropdown.set_sensitive(false);
    content.append(&dropdown);

    let preview = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    preview.set_halign(gtk::Align::Center);
    preview.set_margin_top(6);
    preview.set_margin_bottom(6);

    let portrait = gtk::Picture::new();
    portrait.set_content_fit(gtk::ContentFit::Cover);
    portrait.set_size_request(180, 270);
    portrait.add_css_class("preview-art");
    preview.append(&portrait);

    let right = gtk::Box::new(gtk::Orientation::Vertical, 8);
    right.set_valign(gtk::Align::Start);
    let wide = gtk::Picture::new();
    wide.set_content_fit(gtk::ContentFit::Cover);
    wide.set_size_request(420, 196);
    wide.add_css_class("preview-art");
    right.append(&wide);
    let match_label = gtk::Label::new(Some("No artwork loaded"));
    match_label.set_xalign(0.0);
    match_label.add_css_class("dim-label");
    right.append(&match_label);
    preview.append(&right);
    content.append(&preview);

    let status = gtk::Label::new(Some("Choose the game executable first."));
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.add_css_class("dim-label");
    content.append(&status);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::End);
    let install = gtk::Button::with_label("Approve and install");
    install.add_css_class("suggested-action");
    install.set_sensitive(false);
    actions.append(&install);
    content.append(&actions);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));
    dialog.set_content(Some(&toolbar));

    let selected_path: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    let results: Rc<RefCell<Vec<artwork::SearchResult>>> = Rc::new(RefCell::new(Vec::new()));
    let selected_store: Rc<Cell<Option<u64>>> = Rc::new(Cell::new(None));

    let clear_preview = {
        let portrait = portrait.clone();
        let wide = wide.clone();
        let match_label = match_label.clone();
        Rc::new(move || {
            portrait.set_paintable(None::<&gtk::gdk::Paintable>);
            wide.set_paintable(None::<&gtk::gdk::Paintable>);
            match_label.set_text("No artwork loaded");
        })
    };

    let preview_store = {
        let portrait = portrait.clone();
        let wide = wide.clone();
        let match_label = match_label.clone();
        let status = status.clone();
        let clear_preview = clear_preview.clone();
        Rc::new(move |store_id: Option<u64>| {
            clear_preview();
            let Some(store_id) = store_id else {
                return;
            };
            status.set_text("Loading Steam artwork...");
            let urls = match artwork::details_urls(store_id) {
                Ok(urls) => urls,
                Err(error) => {
                    status.set_text(&format!("Could not load Steam details: {error}"));
                    return;
                }
            };
            let show = |url: Option<String>, picture: &gtk::Picture| -> bool {
                let Some(url) = url else {
                    return false;
                };
                let Ok(bytes) = artwork::tiny(&url) else {
                    return false;
                };
                let bytes = glib::Bytes::from(&bytes);
                let Ok(texture) = gtk::gdk::Texture::from_bytes(&bytes) else {
                    return false;
                };
                picture.set_paintable(Some(&texture));
                true
            };
            let portrait_ok = show(urls.portrait.clone(), &portrait);
            let wide_ok = show(urls.wide.clone(), &wide);
            match (portrait_ok, wide_ok) {
                (true, true) => {
                    match_label.set_text("Steam artwork loaded. Check it, then approve.");
                    status.set_text("Approve the artwork to install the shortcut.");
                }
                _ => {
                    match_label.set_text("Steam artwork partially available.");
                    status.set_text(
                        "Some artwork is unavailable; generated artwork will fill the gaps.",
                    );
                }
            }
        })
    };

    {
        let window_for_choose = window.clone();
        let path_label = path_label.clone();
        let name_row = name_row.clone();
        let status = status.clone();
        let install = install.clone();
        let selected_path = selected_path.clone();
        choose.connect_clicked(move |_| {
            let chooser = gtk::FileDialog::builder()
                .title("Select the game executable")
                .build();
            let path_label = path_label.clone();
            let name_row = name_row.clone();
            let status = status.clone();
            let install = install.clone();
            let selected_path = selected_path.clone();
            chooser.open(
                Some(&window_for_choose),
                None::<&gio::Cancellable>,
                move |result| {
                    let Ok(file) = result else {
                        return;
                    };
                    let Some(path) = file.path() else {
                        return;
                    };
                    let detected = detection::detect_name(&path);
                    path_label.set_text(&path.to_string_lossy());
                    name_row.set_text(&detected);
                    status.set_text("Executable selected. Search Steam to preview artwork.");
                    *selected_path.borrow_mut() = Some(path.to_path_buf());
                    install.set_sensitive(true);
                },
            );
        });
    }

    {
        let dropdown = dropdown.clone();
        let status = status.clone();
        let results = results.clone();
        let selected_store = selected_store.clone();
        let name_row = name_row.clone();
        let preview_store = preview_store.clone();
        let poller_status = status.clone();
        let (sender, receiver) =
            std::sync::mpsc::channel::<Result<Vec<artwork::SearchResult>, String>>();
        search.connect_clicked(move |_| {
            let term = name_row.text().to_string();
            if term.trim().is_empty() {
                status.set_text("Enter a game name first.");
                return;
            }
            status.set_text("Searching Steam...");
            let sender = sender.clone();
            std::thread::spawn(move || {
                let result = artwork::search(&term).map_err(|error| format!("{error:#}"));
                let _ = sender.send(result);
            });
        });
        glib::timeout_add_local(
            std::time::Duration::from_millis(100),
            move || match receiver.try_recv() {
                Ok(result) => {
                    match result {
                        Ok(found) => {
                            let names: Vec<&str> =
                                found.iter().map(|item| item.name.as_str()).collect();
                            dropdown.set_model(Some(&gtk::StringList::new(&names)));
                            dropdown.set_sensitive(!found.is_empty());
                            dropdown.set_selected(0);
                            let first = found.first().map(|item| item.id);
                            selected_store.set(first);
                            if found.is_empty() {
                                poller_status
                                    .set_text("No Steam match. Generated artwork will be used.");
                                preview_store(None);
                            } else {
                                poller_status
                                    .set_text("Select the matching game to preview artwork.");
                                preview_store(first);
                            }
                            *results.borrow_mut() = found;
                        }
                        Err(error) => {
                            poller_status.set_text(&format!("Steam search failed: {error}"));
                            preview_store(None);
                        }
                    }
                    glib::ControlFlow::Continue
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            },
        );
    }

    {
        let dropdown = dropdown.clone();
        let results = results.clone();
        let selected_store = selected_store.clone();
        let preview_store = preview_store.clone();
        dropdown.connect_selected_notify(move |dropdown| {
            let selected = results
                .borrow()
                .get(dropdown.selected() as usize)
                .map(|item| item.id);
            selected_store.set(selected);
            preview_store(selected);
        });
    }

    {
        let dialog = dialog.clone();
        let grid = grid.clone();
        let name_row = name_row.clone();
        let status = status.clone();
        let selected_path = selected_path.clone();
        let selected_store = selected_store.clone();
        install.connect_clicked(move |_| {
            let Some(exe) = selected_path.borrow().clone() else {
                status.set_text("Choose an executable first.");
                return;
            };
            let Some(root) = paths::steam_root() else {
                status.set_text("Steam installation not found.");
                return;
            };
            let user = paths::active_user(&root, None);
            let exe_string = exe.to_string_lossy().into_owned();
            let name = name_row.text().to_string();
            if name.trim().is_empty() {
                status.set_text("Enter a game name.");
                return;
            }
            let result =
                match steam::apply_game(&root, user.as_deref(), &exe_string, name.trim(), "") {
                    Ok(result) => result,
                    Err(error) => {
                        status.set_text(&format!("Install failed: {error}"));
                        return;
                    }
                };
            let store_id = selected_store.get();
            let art_result = artwork::install(&result.grid_dir, result.appid, store_id);
            let message = match art_result {
                Ok(_) => format!(
                    "Installed {} (appid {}). Restart Steam to see it in your library.",
                    name, result.appid
                ),
                Err(error) => format!("Shortcut installed, artwork failed: {error}"),
            };
            status.set_text(&message);
            refresh_library(&grid);
            dialog.close();
        });
    }

    cancel.connect_clicked({
        let dialog = dialog.clone();
        move |_| {
            dialog.close();
        }
    });

    if let Some(path) = initial_path {
        let detected = detection::detect_name(&path);
        path_label.set_text(&path.to_string_lossy());
        name_row.set_text(&detected);
        status.set_text("Executable selected. Searching Steam for artwork...");
        *selected_path.borrow_mut() = Some(path);
        install.set_sensitive(true);
        let search = search.clone();
        glib::timeout_add_seconds_local_once(1, move || {
            search.emit_clicked();
        });
    }

    dialog.present();
}
