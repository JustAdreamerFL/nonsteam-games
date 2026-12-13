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

/// The loading indicator GNOME apps use. Adwaita animates it itself and
/// scales it to the space it is given, so no spinning toggle is needed.
pub fn loading_spinner() -> adw::Spinner {
    adw::Spinner::new()
}

/// Retarget the apply button libadwaita puts inside an `Adw.EntryRow`.
///
/// The template hardcodes `adw-entry-apply-symbolic` (the generic tick) and
/// exposes no way to change it, while the GNOME HIG gives a search field a
/// magnifier. Rewriting the stock button keeps libadwaita's own styling,
/// suggested-action colouring and its show-only-while-editing behaviour, which
/// a hand-built suffix button would have to copy. If a future libadwaita
/// renames the button icon or its style class, the row keeps the tick instead
/// of breaking, so the miss is cosmetic.
pub fn retarget_apply_button(row: &adw::EntryRow, icon_name: &str, tooltip: &str) {
    fn walk(widget: &gtk::Widget, icon_name: &str, tooltip: &str) -> bool {
        let mut child = widget.first_child();
        while let Some(current) = child {
            if let Ok(button) = current.clone().downcast::<gtk::Button>()
                && (button.icon_name().as_deref() == Some("adw-entry-apply-symbolic")
                    || button.has_css_class("apply-button"))
            {
                button.set_icon_name(icon_name);
                button.set_tooltip_text(Some(tooltip));
                #[cfg(debug_assertions)]
                if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
                    let themed = gtk::gdk::Display::default()
                        .map(|display| gtk::IconTheme::for_display(&display).has_icon(icon_name))
                        .unwrap_or(false);
                    println!("APPLY-BUTTON icon={icon_name} themed={themed}");
                }
                return true;
            }
            if walk(&current, icon_name, tooltip) {
                return true;
            }
            child = current.next_sibling();
        }
        false
    }
    walk(row.upcast_ref(), icon_name, tooltip);
}

pub fn run_async<T, F, D>(work: F, done: D)
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
    D: FnOnce(T) + 'static,
{
    let (sender, receiver) = mpsc::channel::<T>();
    std::thread::spawn(move || {
        // Debug harness: stretch an answer so a loading state (a spinner, a
        // disabled button) can be photographed. Release builds never wait.
        #[cfg(debug_assertions)]
        if let Some(ms) = std::env::var("NONSTEAM_TEST_RESULT_DELAY_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
        {
            std::thread::sleep(Duration::from_millis(ms.min(30_000)));
        }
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
            decode_texture(&bytes)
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

/// Turn downloaded bytes into a texture. gdk-pixbuf only knows the formats its
/// loaders cover, and WebP is not one of them on macOS, while Steam serves some
/// artwork (hero banners) as WebP. Fall back to decoding with the image crate
/// and wrapping the pixels in a memory texture.
fn decode_texture(bytes: &[u8]) -> Option<gdk::Texture> {
    let borrowed = glib::Bytes::from(bytes);
    if let Ok(texture) = gdk::Texture::from_bytes(&borrowed) {
        return Some(texture);
    }
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    let stride = width as usize * 4;
    let pixels = glib::Bytes::from_owned(image.into_raw());
    let texture = gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &pixels,
        stride,
    );
    Some(texture.upcast())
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

/// Dialog height transitions use libadwaita's own idiom: a 200 ms timed
/// animation with the default ease-out-cubic. That is the same curve and
/// duration the Adwaita stylesheet uses for control state changes, and it
/// settles fast enough that a sheet growing by a row or two does not feel
/// slow. Gesture driven motion would want a spring instead, a dialog resizing
/// itself has a fixed start and end, so a timed animation is the right tool.
const HEIGHT_ANIMATION_MS: u32 = 200;

/// A height change under this is not worth animating: the motion is invisible
/// and an animation that short only adds noise while the content settles.
const HEIGHT_ANIMATION_MIN_DELTA: i32 = 24;

thread_local! {
    /// Height animations still running, keyed by dialog. Keeping them lets a
    /// new target retarget mid flight instead of stacking a second animation
    /// on the same property (two animations fighting over one value is the
    /// classic AdwAnimation bug).
    static HEIGHT_ANIMATIONS: RefCell<Vec<(glib::WeakRef<adw::Dialog>, adw::TimedAnimation)>> =
        const { RefCell::new(Vec::new()) };
}

thread_local! {
    /// Lower bound on the sheet height, keyed by dialog. A page that is still
    /// filling in measures short for a moment, and following that number would
    /// dip the sheet before it grows again, which reads as the dialog
    /// collapsing. Whoever pushes a page holds the current height until the
    /// page is popped.
    static HEIGHT_FLOORS: RefCell<Vec<(glib::WeakRef<adw::Dialog>, i32)>> =
        const { RefCell::new(Vec::new()) };
}

/// Keep the sheet at least as tall as it is right now, until the matching
/// `release_height_floor`. Call before pushing a page, so the new page can only
/// grow the sheet.
pub fn hold_dialog_height(dialog: &adw::Dialog) {
    let floor = dialog_height_target(dialog);
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        println!("HEIGHT-HOLD floor={floor}");
    }
    HEIGHT_FLOORS.with(|slot| {
        let mut floors = slot.borrow_mut();
        floors.retain(|(watched, _)| watched.upgrade().is_some());
        floors.push((dialog.downgrade(), floor));
    });
}

/// Drop the height floor again, so a smaller page can shrink the sheet. Call
/// when the page that was pushed is popped.
pub fn release_height_floor(dialog: &adw::Dialog) {
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        println!("HEIGHT-RELEASE");
    }
    HEIGHT_FLOORS.with(|slot| {
        slot.borrow_mut()
            .retain(|(watched, _)| watched.upgrade().as_ref() != Some(dialog));
    });
}

fn dialog_height_floor(dialog: &adw::Dialog) -> i32 {
    HEIGHT_FLOORS.with(|slot| {
        slot.borrow()
            .iter()
            .filter(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
            .map(|(_, floor)| *floor)
            .max()
            .unwrap_or(0)
    })
}

fn dialog_natural_height(dialog: &adw::Dialog) -> i32 {
    dialog
        .child()
        .map(|child| {
            child
                .measure(gtk::Orientation::Vertical, dialog.content_width())
                .1
        })
        .unwrap_or(0)
}

/// The tallest a sheet may become before its content has to scroll.
///
/// A preferences page does not ask for a height, it takes the one it is given,
/// so a long Steam result list reports a natural height of a few thousand
/// pixels. Following that number blindly sets `content-height` past the window
/// and the sheet gets clipped at the edge of the screen, so the window the
/// sheet lives in is the limit. A floating sheet has no window ancestor, so it
/// falls back to the monitor it sits on.
fn dialog_height_cap(dialog: &adw::Dialog) -> i32 {
    let window = dialog
        .child()
        .and_then(|child| child.ancestor(gtk::Window::static_type()))
        .and_then(|widget| widget.downcast::<gtk::Window>().ok());
    let window_height = window
        .as_ref()
        .map(|window| window.height())
        .filter(|height| *height > 0);
    let monitor_height = window.as_ref().and_then(|window| {
        let surface = window.surface()?;
        let monitor = surface.display().monitor_at_surface(&surface)?;
        Some(monitor.geometry().height())
    });
    match window_height.or(monitor_height) {
        // Leave the same breathing room libadwaita keeps around a sheet, and
        // keep a floor so a tiny window still gets a usable dialog.
        Some(height) if height > 0 => (height - 96).max(280),
        _ => i32::MAX,
    }
}

/// Height the sheet should aim for: what its content asks for, never below a
/// floor another page asked to hold, and capped to what the window can show.
fn dialog_wanted_height(dialog: &adw::Dialog) -> i32 {
    dialog_natural_height(dialog)
        .max(dialog_height_floor(dialog))
        .min(dialog_height_cap(dialog))
}

/// Height the dialog is heading for: the end value of a running animation,
/// otherwise the height it currently has.
fn dialog_height_target(dialog: &adw::Dialog) -> i32 {
    HEIGHT_ANIMATIONS.with(|slot| {
        let mut animations = slot.borrow_mut();
        animations.retain(|(watched, animation)| {
            watched.upgrade().is_some() && animation.state() == adw::AnimationState::Playing
        });
        animations
            .iter()
            .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
            .map(|(_, animation)| animation.value_to().round() as i32)
            .unwrap_or_else(|| dialog.content_height())
    })
}

fn stop_height_animation(dialog: &adw::Dialog) {
    HEIGHT_ANIMATIONS.with(|slot| {
        let mut animations = slot.borrow_mut();
        for (watched, animation) in animations.iter() {
            if watched.upgrade().as_ref() == Some(dialog) {
                animation.pause();
            }
        }
        animations.retain(|(watched, _)| watched.upgrade().as_ref() != Some(dialog));
    });
}

#[cfg(debug_assertions)]
fn log_dialog_fit(dialog: &adw::Dialog, target: i32, animated: bool) {
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        println!(
            "DIALOG-FIT t_ms={} title={:?} target={target} content_h={} child_h={} animated={animated}",
            glib::monotonic_time() / 1000,
            dialog.title().to_string(),
            dialog.content_height(),
            dialog.child().map(|child| child.height()).unwrap_or(0)
        );
    }
}

#[cfg(not(debug_assertions))]
fn log_dialog_fit(_dialog: &adw::Dialog, _target: i32, _animated: bool) {}

/// Animate the sheet to `to`, starting from the height it has right now, so a
/// retarget while it is still moving continues from the current frame instead
/// of jumping. AdwAnimation skips the whole thing and sets the end value when
/// the user turned animations off or the dialog is not mapped, which is
/// exactly the reduced motion behaviour we want.
fn animate_dialog_height(
    dialog: &adw::Dialog,
    from: i32,
    to: i32,
    duration_ms: u32,
    easing: adw::Easing,
) {
    stop_height_animation(dialog);
    let target = adw::CallbackAnimationTarget::new({
        let dialog = dialog.clone();
        move |value| {
            dialog.set_content_height(value.round() as i32);
            #[cfg(debug_assertions)]
            if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
                println!(
                    "DIALOG-FRAME t_ms={} h={}",
                    glib::monotonic_time() / 1000,
                    value.round()
                );
            }
        }
    });
    let animation = adw::TimedAnimation::new(dialog, from as f64, to as f64, duration_ms, target);
    animation.set_easing(easing);
    animation.play();
    let weak = glib::WeakRef::new();
    weak.set(Some(dialog));
    HEIGHT_ANIMATIONS.with(|slot| {
        let mut animations = slot.borrow_mut();
        animations.retain(|(watched, animation)| {
            watched.upgrade().is_some() && animation.state() == adw::AnimationState::Playing
        });
        animations.push((weak, animation));
    });
    log_dialog_fit(dialog, to, true);
}

/// Fit a dialog whose content changed after it was shown, and animate the
/// change. Adw.Dialog measures its child once, so content that lands later
/// (artwork cards, a group that became visible, a page the flow returned to)
/// only reports its real natural height after the following layout passes:
/// fit now, then keep watching while the content settles. The watch stops as
/// soon as three checks in a row agree, so it costs nothing once the dialog is
/// stable.
pub fn fit_dialog_to_content_later(dialog: &adw::Dialog) {
    settle_dialog_height(dialog);
    let watched = dialog.clone();
    let mut settled = 0u32;
    let mut checks = 0u32;
    glib::timeout_add_local(Duration::from_millis(120), move || {
        checks += 1;
        let natural = dialog_wanted_height(&watched);
        if (natural - dialog_height_target(&watched)).abs() > 2 {
            settle_dialog_height(&watched);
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

/// Send a running height animation to a new end value. Changing the end value of
/// a timed animation in flight makes the sheet jump, because the animation
/// recomputes its value from the original start: being part way along the
/// curve, a larger target moves it by tens of pixels at once. Instead, the
/// running animation is replaced by one that starts where the sheet is right
/// now and keeps only the time the old one had left, which is continuous and
/// takes no extra time.
fn retarget_height_animation(dialog: &adw::Dialog, to: i32) -> bool {
    let running = HEIGHT_ANIMATIONS.with(|slot| {
        let animations = slot.borrow();
        animations
            .iter()
            .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
            .filter(|(_, animation)| animation.state() == adw::AnimationState::Playing)
            .map(|(_, animation)| {
                (
                    animation.value_from(),
                    animation.value_to(),
                    animation.duration(),
                    animation.value(),
                )
            })
    });
    let Some((from, to_old, duration, current)) = running else {
        return false;
    };
    if (to_old - to as f64).abs() <= 2.0 {
        log_dialog_fit(dialog, to, true);
        return true;
    }
    let travelled = if (to_old - from).abs() < 1.0 {
        1.0
    } else {
        ((current - from) / (to_old - from)).clamp(0.0, 1.0)
    };
    // Never squeeze the correction into the last few milliseconds of the old
    // animation: a long distance covered in 60 ms reads as a jump. A retarget
    // gets a real animation of its own, starting from where the sheet is.
    let remaining = ((duration as f64) * (1.0 - travelled)).clamp(150.0, duration as f64) as u32;
    // A correction continues a movement that is already under way, so it uses
    // ease-out: the sheet keeps its momentum instead of slowing to a halt and
    // starting again, which is what ease-in-out would do mid flight.
    animate_dialog_height(
        dialog,
        current.round() as i32,
        to,
        remaining,
        adw::Easing::EaseOutCubic,
    );
    true
}

/// Move a dialog to the height its content needs, animating when the change is
/// big enough to be worth watching and the sheet is already on screen.
fn settle_dialog_height(dialog: &adw::Dialog) {
    let natural = dialog_wanted_height(dialog);
    if natural <= 0 {
        return;
    }
    if retarget_height_animation(dialog, natural) {
        return;
    }
    let current = dialog.content_height();
    if dialog.is_mapped() && (natural - current).abs() >= HEIGHT_ANIMATION_MIN_DELTA {
        animate_dialog_height(
            dialog,
            current,
            natural,
            HEIGHT_ANIMATION_MS,
            adw::Easing::EaseInOutCubic,
        );
    } else {
        // Pin the measured height rather than dropping back to "size to
        // content" (-1): the content of a preferences page does not report a
        // height, so -1 lets libadwaita pick a smaller one and the sheet dips
        // even though nothing about the page changed.
        dialog.set_content_height(natural);
        log_dialog_fit(dialog, natural, false);
    }
}
