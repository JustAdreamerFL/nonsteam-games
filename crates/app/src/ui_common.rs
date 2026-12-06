use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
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

/// Content height for a dialog that would otherwise stay at one fixed size:
/// it grows with the parent window so a large window does not get a small
/// card, but never drops below `base` or exceeds `cap`.
pub fn dialog_height_for_window(window_height: i32, base: i32, cap: i32) -> i32 {
    if window_height <= 0 {
        return base;
    }
    (window_height * 3 / 4).clamp(base, cap)
}

#[cfg(test)]
mod tests {
    use super::dialog_height_for_window;

    #[test]
    fn dialog_height_grows_with_the_window() {
        assert_eq!(dialog_height_for_window(0, 540, 860), 540);
        assert_eq!(dialog_height_for_window(600, 540, 860), 540);
        assert_eq!(dialog_height_for_window(800, 540, 860), 600);
        assert_eq!(dialog_height_for_window(1000, 540, 860), 750);
        assert_eq!(dialog_height_for_window(1400, 540, 860), 860);
    }
}
