//! One drag-and-drop implementation for the whole app window.
//!
//! Every drop target (the main window, the Add Game dialog, the Edit sheet)
//! feeds this module. The module owns the receiver stack and one full-window
//! overlay. While a drag hovers, open dialog sheets become transparent veils,
//! so the main window layer shows through the whole app as one surface.

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

type DropHandler = Rc<dyn Fn(PathBuf)>;

struct DropState {
    receivers: Vec<(u64, DropHandler)>,
    overlays: Vec<glib::WeakRef<gtk::Widget>>,
    veils: Vec<glib::WeakRef<gtk::Widget>>,
    next_token: u64,
    hovered: bool,
}

thread_local! {
    static DROP: RefCell<DropState> = RefCell::new(DropState {
        receivers: Vec::new(),
        overlays: Vec::new(),
        veils: Vec::new(),
        next_token: 0,
        hovered: false,
    });
}

/// The single full-window drop hint layer built in code.
pub fn build_overlay(title: &str, subtitle: &str) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_halign(gtk::Align::Fill);
    root.set_valign(gtk::Align::Fill);
    root.set_visible(false);
    root.add_css_class("drop-overlay");
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(12);
    root.set_margin_end(12);

    let top = gtk::Box::new(gtk::Orientation::Vertical, 0);
    top.set_vexpand(true);
    root.append(&top);

    let middle = gtk::Box::new(gtk::Orientation::Vertical, 8);
    middle.set_halign(gtk::Align::Center);
    middle.set_valign(gtk::Align::Center);
    middle.set_margin_start(18);
    middle.set_margin_end(18);

    let icon = gtk::Image::from_icon_name("list-add-symbolic");
    icon.set_pixel_size(48);
    icon.set_halign(gtk::Align::Center);
    icon.add_css_class("accent");
    middle.append(&icon);

    let title_label = gtk::Label::new(Some(title));
    title_label.set_halign(gtk::Align::Center);
    title_label.set_justify(gtk::Justification::Center);
    title_label.set_wrap(true);
    title_label.add_css_class("title-1");
    middle.append(&title_label);

    let subtitle_label = gtk::Label::new(Some(subtitle));
    subtitle_label.set_halign(gtk::Align::Center);
    subtitle_label.set_justify(gtk::Justification::Center);
    subtitle_label.set_wrap(true);
    subtitle_label.set_max_width_chars(50);
    subtitle_label.add_css_class("dim-label");
    middle.append(&subtitle_label);
    root.append(&middle);

    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bottom.set_vexpand(true);
    root.append(&bottom);
    root
}

/// Track the overlay layer so hover events show and hide it.
pub fn register_overlay(widget: &impl IsA<gtk::Widget>) {
    let widget: gtk::Widget = widget.clone().upcast();
    widget.set_visible(false);
    DROP.with(|state| {
        let mut state = state.borrow_mut();
        state.overlays.retain(|entry| entry.upgrade().is_some());
        let handle = glib::WeakRef::new();
        handle.set(Some(&widget));
        state.overlays.push(handle);
    });
}

/// A dialog sheet registered as a veil is hidden (opacity 0) while a drag
/// hovers, so the single main-window overlay shows through the whole app
/// window with no sheet edge splitting it in two. Only rendering changes;
/// the dialog's drop target still receives the drag as usual.
pub fn register_veil(widget: &impl IsA<gtk::Widget>) {
    let widget: gtk::Widget = widget.clone().upcast();
    DROP.with(|state| {
        let mut state = state.borrow_mut();
        state.veils.retain(|entry| entry.upgrade().is_some());
        let handle = glib::WeakRef::new();
        handle.set(Some(&widget));
        state.veils.push(handle);
    });
}

pub fn unregister_veil(widget: &impl IsA<gtk::Widget>) {
    let widget: gtk::Widget = widget.clone().upcast();
    DROP.with(|state| {
        let mut state = state.borrow_mut();
        state.veils.retain(|entry| match entry.upgrade() {
            Some(current) => current != widget,
            None => false,
        });
    });
    widget.set_opacity(1.0);
}

fn show_overlays(visible: bool) {
    DROP.with(|state| {
        let mut state = state.borrow_mut();
        state.overlays.retain(|entry| entry.upgrade().is_some());
        for entry in &state.overlays {
            if let Some(widget) = entry.upgrade() {
                widget.set_visible(visible);
            }
        }
        state.veils.retain(|entry| entry.upgrade().is_some());
        for entry in &state.veils {
            if let Some(widget) = entry.upgrade() {
                widget.set_opacity(if visible { 0.0 } else { 1.0 });
            }
        }
    });
}

/// Called by every drop target on drag enter/leave and on drop. A short
/// delayed hide bridges the leave/enter pair when a drag crosses from the
/// main window onto a dialog sheet, so the overlay never flickers.
pub fn set_hover(visible: bool) {
    if visible {
        DROP.with(|state| state.borrow_mut().hovered = true);
        show_overlays(true);
        return;
    }
    DROP.with(|state| state.borrow_mut().hovered = false);
    glib::timeout_add_local_once(Duration::from_millis(60), || {
        let still_hovered = DROP.with(|state| state.borrow().hovered);
        if !still_hovered {
            show_overlays(false);
        }
    });
}

/// Register a drop receiver. The newest receiver wins; removing it restores
/// the previous one (the Add Game dialog over the main window, an edit sheet
/// over the dialog, and so on).
pub fn push_receiver(handler: DropHandler) -> u64 {
    DROP.with(|state| {
        let mut state = state.borrow_mut();
        state.next_token += 1;
        let token = state.next_token;
        state.receivers.push((token, handler));
        token
    })
}

pub fn pop_receiver(token: u64) {
    DROP.with(|state| {
        let mut state = state.borrow_mut();
        state.receivers.retain(|(current, _)| *current != token);
    });
}

pub fn deliver(path: PathBuf) -> bool {
    let handler = DROP.with(|state| {
        state
            .borrow()
            .receivers
            .last()
            .map(|(_, handler)| handler.clone())
    });
    if let Some(handler) = handler {
        handler(path);
        true
    } else {
        false
    }
}

/// Install the one GTK file drop target on `widget`. Every layer uses this
/// same function; the drop is routed through the receiver stack and the
/// overlay comes from the registered layers.
pub fn install_target(widget: &impl IsA<gtk::Widget>) {
    let actions = gdk::DragAction::COPY | gdk::DragAction::MOVE;
    for content_type in [gdk::FileList::static_type(), glib::Type::STRING] {
        let target = gtk::DropTarget::new(content_type, actions);
        target.connect_enter(|_, _, _| {
            set_hover(true);
            gdk::DragAction::COPY
        });
        target.connect_leave(|_| set_hover(false));
        target.connect_drop(|_, value, _, _| {
            set_hover(false);
            if let Some(path) = drop_path(value)
                && path.is_file()
            {
                return deliver(path);
            }
            false
        });
        widget.add_controller(target);
    }
}

fn drop_path(value: &glib::Value) -> Option<PathBuf> {
    if let Ok(list) = value.get::<gdk::FileList>()
        && let Some(file) = list.files().first()
    {
        return file.path();
    }
    if let Ok(text) = value.get::<String>() {
        return path_from_uri_list(&text);
    }
    None
}

fn path_from_uri_list(text: &str) -> Option<PathBuf> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Ok((path, _)) = glib::filename_from_uri(line) {
            return Some(path);
        }
        let path = PathBuf::from(line);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::path_from_uri_list;

    #[test]
    fn parses_uri_list_drops() {
        assert_eq!(
            path_from_uri_list("file:///tmp/game.exe\n"),
            Some(std::path::PathBuf::from("/tmp/game.exe"))
        );
    }
}
