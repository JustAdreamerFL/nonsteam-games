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

/// Let libadwaita size a dialog from what it currently contains: the dialog
/// keeps its `content-width` and takes the natural height of its child, capped
/// by the space it is presented in. Call it again after the content changes
/// (async artwork, an expanded row, a page that grew) so the sheet follows the
/// content instead of a fixed number with a guessed floor.
pub fn fit_dialog_to_content(dialog: &adw::Dialog) {
    dialog.set_content_height(-1);
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        println!(
            "DIALOG-FIT t_ms={} title={:?} content_h={} child_h={}",
            glib::monotonic_time() / 1000,
            dialog.title().to_string(),
            dialog.content_height(),
            dialog.child().map(|child| child.height()).unwrap_or(0)
        );
    }
}

/// Fit a dialog whose content changed after it was shown. Adw.Dialog measures
/// its child once, so content that lands later (artwork cards, a group that
/// became visible, a page the flow returned to) only reports its real natural
/// height after the following layout passes. Fit right away, then re-fit while
/// the content settles: the watch stops as soon as three checks in a row agree,
/// so it costs nothing once the dialog is stable.
pub fn fit_dialog_to_content_later(dialog: &adw::Dialog) {
    fit_dialog_to_content(dialog);
    let watched = dialog.clone();
    let mut settled = 0u32;
    let mut checks = 0u32;
    glib::timeout_add_local(Duration::from_millis(120), move || {
        checks += 1;
        let natural = watched
            .child()
            .map(|child| {
                child
                    .measure(gtk::Orientation::Vertical, watched.content_width())
                    .1
            })
            .unwrap_or(0);
        if (natural - watched.content_height()).abs() > 2 {
            fit_dialog_to_content(&watched);
            settled = 0;
        } else {
            settled += 1;
        }
        if settled >= 3 || checks >= 25 {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}
