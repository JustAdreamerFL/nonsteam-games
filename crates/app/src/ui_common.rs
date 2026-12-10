use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use crate::image_cache::ByteLru;

const TEXTURE_CACHE_BUDGET: usize = 64 * 1024 * 1024;

thread_local! {
    static TEXTURE_CACHE: RefCell<ByteLru<gdk::Texture>> =
        RefCell::new(ByteLru::new(TEXTURE_CACHE_BUDGET));
}

fn texture_bytes(texture: &gdk::Texture) -> usize {
    (texture.width().max(1) as usize)
        .saturating_mul(texture.height().max(1) as usize)
        .saturating_mul(4)
}

/// A loading spinner in the Adwaita look: `Adw.Spinner` when the running
/// libadwaita has it (1.6 and newer) and a `Gtk.Spinner` otherwise. The app
/// still ships against the 1.5 stack that Ubuntu 24.04 provides, so the
/// Adwaita widget is created by class name instead of the compile time
/// binding. Unlike `Gtk.Spinner`, `Adw.Spinner` keeps animating when the
/// desktop turns animations off.
pub fn loading_spinner() -> gtk::Widget {
    if adw::minor_version() >= 6
        && let Some(widget) = adw_spinner()
    {
        return widget;
    }
    let spinner = gtk::Spinner::new();
    spinner.start();
    spinner.upcast()
}

fn adw_spinner() -> Option<gtk::Widget> {
    let builder = gtk::Builder::new();
    builder
        .add_from_string(r#"<interface><object class="AdwSpinner" id="spinner"/></interface>"#)
        .ok()?;
    builder.object("spinner")
}

/// Shows or hides a spinner from [`loading_spinner`]. Only the fallback
/// `Gtk.Spinner` needs to be stopped, `Adw.Spinner` animates on its own.
pub fn set_spinner_active(spinner: &gtk::Widget, active: bool) {
    if let Some(fallback) = spinner.downcast_ref::<gtk::Spinner>() {
        fallback.set_spinning(active);
    }
    spinner.set_visible(active);
}

pub fn run_async<T, F, D>(work: F, done: D)
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
    D: FnOnce(T) + 'static,
{
    let (sender, receiver) = mpsc::channel::<T>();
    std::thread::spawn(move || {
        let result = work();
        let _ = sender.send(result);
    });
    let mut done = Some(done);
    glib::timeout_add_local(Duration::from_millis(60), move || {
        match receiver.try_recv() {
            Ok(value) => {
                if let Some(callback) = done.take() {
                    callback(value);
                }
                glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
        }
    });
}

pub fn load_texture_async<F>(url: String, done: F)
where
    F: FnOnce(Option<gdk::Texture>) + 'static,
{
    if url.is_empty() {
        done(None);
        return;
    }
    if let Some(texture) = TEXTURE_CACHE.with(|cache| cache.borrow_mut().get(&url).cloned()) {
        done(Some(texture));
        return;
    }
    let cache_key = url.clone();
    run_async(
        move || -> Option<gdk::Texture> {
            let bytes = nonsteam_core::artwork::fetch_bytes(&url).ok()?;
            let bytes = glib::Bytes::from(&bytes);
            gdk::Texture::from_bytes(&bytes).ok()
        },
        move |texture| {
            if let Some(texture) = &texture {
                let bytes = texture_bytes(texture);
                TEXTURE_CACHE.with(|cache| {
                    cache.borrow_mut().insert(cache_key, texture.clone(), bytes);
                });
            }
            done(texture);
        },
    );
}

pub fn load_local_texture(path: &Path) -> Option<gdk::Texture> {
    let key = format!("file:{}", path.to_string_lossy());
    if let Some(texture) = TEXTURE_CACHE.with(|cache| cache.borrow_mut().get(&key).cloned()) {
        return Some(texture);
    }
    let texture = gdk::Texture::from_file(&gtk::gio::File::for_path(path)).ok();
    if let Some(texture) = &texture {
        let bytes = texture_bytes(texture);
        TEXTURE_CACHE.with(|cache| {
            cache.borrow_mut().insert(key, texture.clone(), bytes);
        });
    }
    texture
}

pub fn set_picture_from_path(picture: &gtk::Picture, path: Option<&Path>) {
    match path.and_then(load_local_texture) {
        Some(texture) => picture.set_paintable(Some(&texture)),
        None => picture.set_paintable(None::<&gdk::Paintable>),
    }
}

pub fn set_picture_from_texture(picture: &gtk::Picture, texture: Option<&gdk::Texture>) {
    match texture {
        Some(texture) => picture.set_paintable(Some(texture)),
        None => picture.set_paintable(None::<&gdk::Paintable>),
    }
}

pub fn toast(overlay: &adw::ToastOverlay, text: &str) {
    overlay.add_toast(adw::Toast::new(text));
}

/// Height for a dialog that should fit its content: the content's natural
/// height plus `padding` is the cap, the container (window or parent dialog)
/// is the upper bound, and `base` keeps small dialogs from shrinking below
/// their design size.
pub fn dialog_height_for_content(
    container_height: i32,
    base: i32,
    content_natural: i32,
    padding: i32,
) -> i32 {
    let available = if container_height > 0 {
        container_height - 96
    } else {
        base
    };
    (content_natural + padding)
        .max(base)
        .min(available.max(base))
}

/// Natural height the dialog content asks for at the dialog's width.
pub fn dialog_content_natural(dialog: &adw::Dialog) -> i32 {
    let width = dialog.content_width();
    dialog
        .child()
        .map(|child| child.measure(gtk::Orientation::Vertical, width).1)
        .unwrap_or(0)
}

/// Size a dialog from what its own content needs instead of a fixed number:
/// measures the content at the dialog's width and applies the dynamic cap.
pub fn fit_dialog_to_content(dialog: &adw::Dialog, container_height: i32, base: i32, padding: i32) {
    fit_dialog_to_content_reserving(dialog, container_height, base, padding, 0);
}

/// Like [`fit_dialog_to_content`], but reserves `reserved_height` for content
/// that arrives later (asynchronously loaded grids), so the dialog opens at
/// its final size instead of resizing once the data lands.
pub fn fit_dialog_to_content_reserving(
    dialog: &adw::Dialog,
    container_height: i32,
    base: i32,
    padding: i32,
    reserved_height: i32,
) {
    let natural = dialog_content_natural(dialog) + reserved_height;
    let height = dialog_height_for_content(container_height, base, natural, padding);
    let current = dialog.content_height();
    if dialog.is_mapped() && (height - current).abs() >= 8 {
        animate_dialog_height(dialog, current, height);
    } else {
        dialog.set_content_height(height);
    }
}

/// Ease a presented dialog to its new height instead of snapping when the
/// content arrives asynchronously (artwork grids, review pages).
fn animate_dialog_height(dialog: &adw::Dialog, from: i32, to: i32) {
    const STEPS: u32 = 10;
    let dialog = dialog.clone();
    let mut step = 0u32;
    glib::timeout_add_local(Duration::from_millis(16), move || {
        step += 1;
        let t = step as f64 / STEPS as f64;
        let eased = 1.0 - (1.0 - t).powi(3);
        dialog.set_content_height((from as f64 + (to - from) as f64 * eased).round() as i32);
        if step >= STEPS {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

#[cfg(test)]
mod tests {
    use super::dialog_height_for_content;

    #[test]
    fn dialog_height_fits_content_within_the_window() {
        // Content shorter than the base keeps the base.
        assert_eq!(dialog_height_for_content(0, 540, 300, 24), 540);
        // Content plus padding wins over the base.
        assert_eq!(dialog_height_for_content(1150, 540, 690, 24), 714);
        // A small window bounds the dialog instead of the content.
        assert_eq!(dialog_height_for_content(600, 540, 690, 24), 540);
        assert_eq!(dialog_height_for_content(700, 540, 690, 24), 604);
        // A huge window does not inflate a short dialog.
        assert_eq!(dialog_height_for_content(2000, 540, 400, 24), 540);
    }
}
