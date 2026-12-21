use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::image_cache::ByteLru;

const TEXTURE_CACHE_BUDGET: usize = 64 * 1024 * 1024;

type TextureCallback = Box<dyn FnOnce(Option<gdk::Texture>)>;

thread_local! {
    static TEXTURE_CACHE: RefCell<ByteLru<gdk::Texture>> =
        RefCell::new(ByteLru::new(TEXTURE_CACHE_BUDGET));
    // Callbacks waiting on a URL whose bytes are already being fetched. A
    // second caller (a slot card picking the variant the preview is loading)
    // joins the same request instead of downloading the picture twice.
    static TEXTURE_IN_FLIGHT: RefCell<HashMap<String, Vec<TextureCallback>>> =
        RefCell::new(HashMap::new());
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

/// A button that swaps in a spinner next to its label while a background
/// action runs. Shared by Create Shortcut and Save changes so every long
/// wait looks the same. The button carries the spinner from the start
/// (hidden), so busy and idle have the same width and the footer never
/// shifts when the work begins.
#[derive(Clone)]
pub struct BusyButton {
    button: gtk::Button,
    spinner: adw::Spinner,
}

impl BusyButton {
    pub fn new(button: &gtk::Button) -> Self {
        let text = button
            .label()
            .map(|label| label.to_string())
            .unwrap_or_default();
        let spinner = loading_spinner();
        spinner.set_visible(false);
        let caption = gtk::Label::new(Some(&text));
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        content.set_halign(gtk::Align::Center);
        content.append(&spinner);
        content.append(&caption);
        button.set_child(Some(&content));
        Self {
            button: button.clone(),
            spinner,
        }
    }

    pub fn set_busy(&self, busy: bool) {
        self.spinner.set_visible(busy);
        self.button.set_sensitive(!busy);
    }
}

thread_local! {
    /// Running smooth scroll animations; kept alive until they finish.
    static SCROLL_ANIMATIONS: RefCell<Vec<adw::TimedAnimation>> =
        const { RefCell::new(Vec::new()) };
}

/// Animate the scroller to `target` with the same ease-out curve and timing
/// as Adwaita's other movement, so the reveal does not snap. `done` runs once
/// the movement finishes (or immediately when already there).
fn animate_scroller_to(scroller: &gtk::ScrolledWindow, target: f64, done: Option<Rc<dyn Fn()>>) {
    let adjustment = scroller.vadjustment();
    let from = adjustment.value();
    if (target - from).abs() < 0.5 {
        adjustment.set_value(target);
        if let Some(done) = done {
            done();
        }
        return;
    }
    let adjustment_for_target = adjustment.clone();
    let target_obj = adw::CallbackAnimationTarget::new(move |value| {
        adjustment_for_target.set_value(value);
    });
    let animation = adw::TimedAnimation::new(scroller, from, target, 160, target_obj);
    animation.set_easing(adw::Easing::EaseOutCubic);
    if let Some(done) = done {
        animation.connect_done(move |_| done());
    }
    SCROLL_ANIMATIONS.with(|slot| {
        let mut animations = slot.borrow_mut();
        animations.retain(|animation| animation.state() == adw::AnimationState::Playing);
        animations.push(animation.clone());
    });
    animation.play();
}

/// Scroll the nearest ancestor `Gtk.ScrolledWindow` so `widget` is fully
/// visible, then focus it. Retries briefly because the expansion and the
/// dialog height animation change the viewport over a few frames.
pub fn reveal_widget_in_scroller_and_focus(widget: &impl IsA<gtk::Widget>) {
    reveal_widget_in_scroller_inner(widget, true);
}

/// Scroll `widget` fully into view with a margin without touching focus.
pub fn reveal_widget_in_scroller(widget: &impl IsA<gtk::Widget>) {
    reveal_widget_in_scroller_inner(widget, false);
}

fn reveal_widget_in_scroller_inner(widget: &impl IsA<gtk::Widget>, focus: bool) {
    let widget = widget.clone().upcast::<gtk::Widget>();
    let attempts = Rc::new(Cell::new(0u32));
    glib::timeout_add_local(Duration::from_millis(50), move || {
        if widget.root().is_none() {
            return glib::ControlFlow::Break;
        }
        let mut scroller = None;
        let mut parent = widget.parent();
        while let Some(current) = parent {
            if let Ok(found) = current.clone().downcast::<gtk::ScrolledWindow>() {
                scroller = Some(found);
                break;
            }
            parent = current.parent();
        }
        let Some(scroller) = scroller else {
            return glib::ControlFlow::Break;
        };
        if scroller.is_mapped()
            && scroller.height() > 0
            && let Some(bounds) = widget.compute_bounds(&scroller)
            && bounds.height() > 1.0
        {
            let adjustment = scroller.vadjustment();
            let top = adjustment.value() + f64::from(bounds.y());
            let bottom = top + f64::from(bounds.height());
            let visible_top = adjustment.value();
            let visible_bottom = visible_top + adjustment.page_size();
            let margin = 12.0;
            let focus_widget = widget.clone();
            let done: Option<Rc<dyn Fn()>> = focus.then(|| {
                Rc::new(move || {
                    focus_widget.grab_focus();
                }) as Rc<dyn Fn()>
            });
            if bottom + margin > visible_bottom {
                let target = (bottom + margin - adjustment.page_size())
                    .min(adjustment.upper() - adjustment.page_size())
                    .max(0.0);
                animate_scroller_to(&scroller, target, done);
            } else if top - margin < visible_top {
                animate_scroller_to(&scroller, (top - margin).max(0.0), done);
            } else if let Some(done) = done {
                done();
            }
            return glib::ControlFlow::Break;
        }
        attempts.set(attempts.get() + 1);
        if attempts.get() >= 40 {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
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

/// The cached texture for `url`, if one was downloaded before. Lets a
/// caller swap in an already-loaded image synchronously instead of showing
/// a spinner while the same bytes load again.
pub fn cached_texture(url: &str) -> Option<gdk::Texture> {
    TEXTURE_CACHE.with(|cache| cache.borrow_mut().get(url).cloned())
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
    let mut done = Some(done);
    let already_running = TEXTURE_IN_FLIGHT.with(|in_flight| {
        let mut map = in_flight.borrow_mut();
        let callback = Box::new(done.take().expect("texture callback"));
        if let Some(waiters) = map.get_mut(&url) {
            waiters.push(callback);
            true
        } else {
            map.insert(url.clone(), vec![callback]);
            false
        }
    });
    if already_running {
        return;
    }
    let cache_key = url.clone();
    let requeue = url.clone();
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
            let waiters = TEXTURE_IN_FLIGHT
                .with(|in_flight| in_flight.borrow_mut().remove(&requeue).unwrap_or_default());
            for callback in waiters {
                callback(texture.clone());
            }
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
    // Artwork files are overwritten in place when a variant is applied or the
    // official art is restored, so the path alone would keep serving the old
    // texture. The file size and modification time make a rewritten file a
    // new cache entry.
    let key = match std::fs::metadata(path) {
        Ok(meta) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            format!(
                "file:{}:{}:{}",
                path.to_string_lossy(),
                meta.len(),
                modified
            )
        }
        Err(_) => format!("file:{}", path.to_string_lossy()),
    };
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

const TOAST_TIMEOUT_SECONDS: u32 = 4;

/// Build a toast that dismisses itself after a few seconds. The library
/// default is supposed to time out too, but explicit timeouts keep toasts
/// from staying up forever when a window is not focused.
pub fn new_toast(text: &str) -> adw::Toast {
    let toast = adw::Toast::new(text);
    toast.set_timeout(TOAST_TIMEOUT_SECONDS);
    toast
}

pub fn toast(overlay: &adw::ToastOverlay, text: &str) {
    overlay.add_toast(new_toast(text));
}

type NeededEntry = (glib::WeakRef<adw::Dialog>, i32, i32, i32);
type CorrectionEntry = (String, i32, i32, i32, i32);
type HostResizeListener = Rc<dyn Fn(i32, i32)>;
type PendingHostResize = (
    glib::WeakRef<adw::Dialog>,
    Rc<Cell<(i32, i32)>>,
    Rc<Cell<bool>>,
);

thread_local! {
    /// Height animations still running, keyed by dialog. Keeping them lets a
    /// new target retarget mid flight instead of stacking a second animation
    /// on the same property (two animations fighting over one value is the
    /// classic AdwAnimation bug).
    static HEIGHT_ANIMATIONS: RefCell<Vec<(glib::WeakRef<adw::Dialog>, adw::TimedAnimation)>> =
        const { RefCell::new(Vec::new()) };

    /// Lower bound on the sheet height, keyed by dialog. A page that is still
    /// filling in measures short for a moment, and following that number would
    /// dip the sheet before it grows again, which reads as the dialog
    /// collapsing. Whoever pushes a page holds the current height until the
    /// page is popped.
    static HEIGHT_FLOORS: RefCell<Vec<(glib::WeakRef<adw::Dialog>, i32)>> =
        const { RefCell::new(Vec::new()) };

    /// Height that actually fits the content, keyed by dialog, by the
    /// width it was measured at and by the measured natural height it was
    /// learned for. The natural measure can come up short against a
    /// scroller's own upper bound (a header bar allocated at its minimum
    /// contributes more than its natural height to the total), which
    /// leaves the sheet a few pixels short and a scrollbar showing on
    /// hover over content that visibly fits. The correction is learned
    /// from the scroller overflow at the pinned height and reused while
    /// the measured natural height at that width is unchanged. The
    /// measured width is part of the key because the same natural height
    /// can need a different fitting height at a different sheet width.
    static HEIGHT_NEEDED: RefCell<Vec<NeededEntry>> = const { RefCell::new(Vec::new()) };

    /// Corrections learned for a dialog title, design width, measured
    /// width and measured natural height, kept across dialog instances
    /// and across runs. The widths are part of the key because different
    /// dialogs share a title (the artwork picker and the single artwork
    /// preview are both titled after their slot), and the same dialog at
    /// a different sheet width can measure the same natural height yet
    /// need a different fitting height: a correction learned for one
    /// must never pin the other. The correction above dies with its
    /// dialog, so without this the first fit of every later opening lands
    /// a few pixels short and jumps taller once the overflow is
    /// observable, right after the presentation animation finishes.
    /// Remembering it by title lets the very first pin of a reopened
    /// dialog already be the height that fits.
    static HEIGHT_CORRECTIONS: RefCell<Vec<CorrectionEntry>> =
        const { RefCell::new(Vec::new()) };

    /// Fixed chrome outside the main scroller (header bars, footers and
    /// margins), measured whenever a scroller is stretched over its
    /// viewport, keyed by dialog and also by title across instances. The
    /// readout is structural it does not depend on the content state, so
    /// one measurement makes the fitting height a pure function of the
    /// content upper bound: overhead plus upper, the same after every
    /// expand/collapse cycle instead of drifting with learned entries.
    static HEIGHT_OVERHEAD: RefCell<Vec<(glib::WeakRef<adw::Dialog>, i32)>> =
        const { RefCell::new(Vec::new()) };
    static HEIGHT_OVERHEAD_TITLES: RefCell<Vec<(String, i32, i32)>> =
        const { RefCell::new(Vec::new()) };

    /// When each dialog was presented, keyed by dialog. Height fitting must
    /// not run its own animation on top of libadwaita's stock presentation
    /// animation: a bottom sheet sliding up while also growing or shrinking
    /// under our 200 ms height animation reads as a stretching custom
    /// animation instead of the stock one. Inside this window an already
    /// pinned height stays frozen until the presentation is done.
    static PRESENTED_AT: RefCell<Vec<(glib::WeakRef<adw::Dialog>, Instant)>> =
        const { RefCell::new(Vec::new()) };

    /// Design width each dialog was built with, captured when its resize
    /// watcher arms. The staged content width changes with the host
    /// width (see `update_stage_content_width`), so anything keyed by
    /// width must key by this instead of the live property.
    static DESIGN_WIDTHS: RefCell<Vec<(glib::WeakRef<adw::Dialog>, i32)>> =
        const { RefCell::new(Vec::new()) };

    /// Height pinned at the start of the current presentation, keyed by
    /// dialog. The first settle during a presentation pins once from
    /// measures and records it here; later settles in the same
    /// presentation leave it alone, because the allocation based wanted
    /// height moves around while allocations catch up and would step
    /// the sheet up and down under the stock slide.
    static PRESENTATION_PINNED: RefCell<Vec<(glib::WeakRef<adw::Dialog>, i32)>> =
        const { RefCell::new(Vec::new()) };

    /// Host window registered for a dialog that is about to be presented.
    /// Before `present` the dialog has no window ancestor, so measuring it
    /// would use the monitor height and the design width instead of the
    /// window it will actually live in, and the first correct pin would
    /// land a frame into the stock presentation slide. Registering the
    /// presentation parent window lets the pre-present pin measure and
    /// cap exactly as the sheet will be allocated.
    static HOST_WINDOWS: RefCell<Vec<(glib::WeakRef<adw::Dialog>, gtk::Window)>> =
        const { RefCell::new(Vec::new()) };

    /// Callbacks fired after the host window size changes, keyed by dialog.
    /// Slot reflow, the picker centering margins and the preview header all
    /// follow the same allocations as the height fit, so they run from the
    /// same resize report instead of each polling on its own 120 ms timer.
    static HOST_RESIZE_LISTENERS: RefCell<Vec<(glib::WeakRef<adw::Dialog>, HostResizeListener)>> =
        const { RefCell::new(Vec::new()) };
    /// Latest host size queued for the next frame, per dialog. Resize
    /// listeners must not mutate widgets from inside the surface layout
    /// report itself: reparenting rows there re-enters layout and can spin
    /// the frame loop. The tick callback runs them just before the next
    /// frame is drawn instead.
    static HOST_RESIZE_PENDING: RefCell<Vec<PendingHostResize>> = const { RefCell::new(Vec::new()) };
}

/// Dialog height transitions use libadwaita's own idiom: a 200 ms timed
/// animation with an ease-in-out curve, close to the duration of the
/// navigation page transitions it accompanies. A dialog resizing itself has
/// a fixed start and end, so a timed animation is the right tool. Gesture
/// driven motion would want a spring instead. Expander reveals are the
/// exception: libadwaita animates those itself, so height changes that land
/// while a revealer is mid flight are pinned instantly frame by frame
/// instead (see `settle_dialog_height`).
const HEIGHT_ANIMATION_MS: u32 = 200;

/// A height change under this is not worth animating: the motion is invisible
/// and an animation that short only adds noise while the content settles.
const HEIGHT_ANIMATION_MIN_DELTA: i32 = 24;

/// How long libadwaita's own presentation animation runs, generously. No
/// height animation of ours may overlap it (see `PRESENTED_AT`).
const PRESENTATION_GUARD: Duration = Duration::from_millis(350);

/// Record that a dialog was just presented, so height fitting can keep its
/// hands off the sheet until the stock presentation animation is done.
pub fn mark_dialog_presented(dialog: &adw::Dialog) {
    PRESENTED_AT.with(|slot| {
        let mut entries = slot.borrow_mut();
        entries.retain(|(watched, _)| watched.upgrade().is_some());
        match entries
            .iter_mut()
            .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
        {
            Some(entry) => entry.1 = Instant::now(),
            None => entries.push((dialog.downgrade(), Instant::now())),
        }
    });
}

pub fn dialog_presenting(dialog: &adw::Dialog) -> bool {
    presented_age(dialog).is_some_and(|age| age < PRESENTATION_GUARD)
}

fn presented_age(dialog: &adw::Dialog) -> Option<Duration> {
    PRESENTED_AT.with(|slot| {
        slot.borrow()
            .iter()
            .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
            .map(|(_, at)| at.elapsed())
    })
}

thread_local! {
    /// Dialogs that already follow the size of the window they live in.
    static RESIZE_WATCHED: RefCell<Vec<glib::WeakRef<adw::Dialog>>> =
        const { RefCell::new(Vec::new()) };

    /// Dialogs with a resize refit already queued for the next idle turn.
    /// A window drag reports a size change per frame, and this queue keeps
    /// those reports to one refit per frame instead of one per report.
    static RESIZE_PENDING: RefCell<Vec<glib::WeakRef<adw::Dialog>>> =
        const { RefCell::new(Vec::new()) };

    /// Dialogs that already run the window size poll described below.
    static WINDOW_POLL_WATCHED: RefCell<Vec<glib::WeakRef<adw::Dialog>>> =
        const { RefCell::new(Vec::new()) };

    /// Window size last seen by the instant resize refit, keyed by dialog.
    /// The surface layout signal also fires for our own pins, so an instant
    /// refit must only run when the window itself actually changed size or
    /// every pin would retrigger the next one and the sheet height would
    /// bounce between neighbouring values.
    static RESIZE_LAST_SIZE: RefCell<Vec<(glib::WeakRef<adw::Dialog>, i32, i32)>> =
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
    let width = dialog_measure_width(dialog);
    dialog
        .child()
        .map(|child| child.measure(gtk::Orientation::Vertical, width.max(0)).1)
        .unwrap_or(0)
}

/// The window the sheet lives in, if it is attached to one. An attached
/// sheet hangs in an `Adw.DialogHost` inside that window, so its content
/// root reports a widget root and only the ancestor walk finds the window.
fn dialog_window(dialog: &adw::Dialog) -> Option<gtk::Window> {
    let actual = dialog
        .child()
        .and_then(|child| child.ancestor(gtk::Window::static_type()))
        .and_then(|widget| widget.downcast::<gtk::Window>().ok());
    actual.or_else(|| {
        HOST_WINDOWS.with(|slot| {
            slot.borrow()
                .iter()
                .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
                .map(|(_, window)| window.clone())
        })
    })
}

/// Remember which window `dialog` is about to be presented on, by walking
/// the presentation parent up to its window. Called from `present_dialog`
/// so the fitting pin below measures at the real host size.
pub fn register_dialog_host_window(dialog: &adw::Dialog, parent: &impl IsA<gtk::Widget>) {
    let widget = parent.upcast_ref::<gtk::Widget>();
    let window = widget
        .ancestor(gtk::Window::static_type())
        .and_then(|ancestor| ancestor.downcast::<gtk::Window>().ok())
        .or_else(|| widget.clone().downcast::<gtk::Window>().ok());
    let Some(window) = window else {
        return;
    };
    HOST_WINDOWS.with(|slot| {
        let mut entries = slot.borrow_mut();
        entries.retain(|(watched, _)| watched.upgrade().is_some());
        match entries
            .iter_mut()
            .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
        {
            Some(entry) => entry.1 = window,
            None => entries.push((dialog.downgrade(), window)),
        }
    });
}

/// Pin the fitting height from measures before the stock presentation
/// animation draws its first frame. Without this the sheet opens at
/// libadwaita's own allocation and the first settle a frame in steps it to
/// the fitting height underneath the slide, which reads as the dialog
/// resizing while it animates in. The registered host window makes the
/// measures and the height cap match the window the sheet will live in;
/// after presenting, `dialog_window` finds that same window as an
/// ancestor, so the override only matters until the map.
pub fn pin_dialog_height_before_present(dialog: &adw::Dialog, parent: &impl IsA<gtk::Widget>) {
    register_dialog_host_window(dialog, parent);
    // Arm the watcher first so the design width is recorded before staging
    // changes the live content width, then stage explicitly: a caller that
    // already fitted before presenting armed the watcher without a host
    // window, so its staging could not know the narrow width yet.
    arm_dialog_resize_watcher(dialog);
    update_stage_content_width(dialog);
    propagate_natural_height(dialog);
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        println!(
            "PIN-BEFORE title={:?} content_h={} wanted={} natural={} measure_w={} host_w={}",
            dialog.title().to_string(),
            dialog.content_height(),
            dialog_wanted_height(dialog),
            dialog_natural_height(dialog),
            dialog_measure_width(dialog),
            dialog_window(dialog)
                .map(|window| window.width())
                .unwrap_or(-1)
        );
    }
    // AdwDialog starts at a default content height of 200, not -1, so an
    // unset-height check would never pin and the first correct height would
    // land a frame into the presentation slide instead.
    settle_dialog_height(dialog);
    // The pre-present pin is the presentation pin: record it so the first
    // settle during the slide does not step the sheet again when measures
    // taken after the first allocation differ by a few pixels. The fit
    // watch still settles to the allocation based height once the stock
    // animation is done.
    let pin = dialog.content_height();
    if pin > 0 {
        PRESENTATION_PINNED.with(|slot| {
            let mut entries = slot.borrow_mut();
            entries.retain(|(watched, _)| watched.upgrade().is_some());
            match entries
                .iter_mut()
                .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
            {
                Some(entry) => entry.1 = pin,
                None => entries.push((dialog.downgrade(), pin)),
            }
        });
    }
}

/// Width of the window the sheet lives in, or the sheet's own content width
/// while it has none. Lets callers estimate the width a sheet will actually
/// be allocated (a bottom-sheet breakout in a narrow window gets the window
/// width, not its content width) before the first allocation happens.
pub fn dialog_host_width(dialog: &adw::Dialog) -> i32 {
    dialog_window(dialog)
        .map(|window| window.width())
        .filter(|width| *width > 0)
        .unwrap_or_else(|| dialog.content_width())
}

/// Width a sheet is actually allocated at a given host width: the design
/// width, or the host width minus the side margins of whichever stage the
/// sheet is in. Above 360 px of host width the sheet keeps 30 px margins
/// on each side (the floating sheet's window margins, and the bottom
/// sheet margins the staged content width leaves, see
/// `update_stage_content_width`); at or below 360 px it goes flush to
/// the edges like stock narrow does. 360 px is the bottom sheet minimum
/// natural width libadwaita itself uses, and the width at which a stock
/// narrow dialog such as About goes flush.
pub fn staged_sheet_width(content_width: i32, host_width: i32) -> i32 {
    if host_width <= 360 {
        host_width
    } else {
        content_width.min(host_width - 60).max(0)
    }
}

/// Width this dialog was built with, before any staging changed the
/// live content width. Learned overheads and corrections are keyed by
/// it so staging does not fragment them per host width.
fn design_width(dialog: &adw::Dialog) -> i32 {
    DESIGN_WIDTHS
        .with(|slot| {
            slot.borrow()
                .iter()
                .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
                .map(|entry| entry.1)
                .filter(|width| *width > 0)
        })
        .unwrap_or_else(|| dialog.content_width())
}

/// Record the design width a dialog was built with, before its content can
/// change what `content_width()` reports. AdwDialog reports the live
/// allocation there once the child is wider than the request, so learning
/// the width late (after tiles are appended, or after the first layout)
/// makes later staged-width calculations chase the allocation they are
/// supposed to control.
pub fn register_dialog_design_width(dialog: &adw::Dialog, width: i32) {
    if width <= 0 {
        return;
    }
    DESIGN_WIDTHS.with(|slot| {
        let mut entries = slot.borrow_mut();
        entries.retain(|(watched, _)| watched.upgrade().is_some());
        match entries
            .iter_mut()
            .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
        {
            Some(entry) => entry.1 = width,
            None => entries.push((dialog.downgrade(), width)),
        }
    });
}

/// Width the sheet will be allocated at in the host window it currently
/// lives in, computed from the design width and the host width instead of the
/// live content allocation.
#[allow(dead_code)]
pub fn dialog_sheet_width(dialog: &adw::Dialog) -> i32 {
    staged_sheet_width(design_width(dialog), dialog_host_width(dialog))
}

/// Same staged width for a known host width, used before the dialog has a
/// window ancestor of its own.
#[allow(dead_code)]
pub fn dialog_sheet_width_for_host(dialog: &adw::Dialog, host_width: i32) -> i32 {
    staged_sheet_width(design_width(dialog), host_width)
}

/// Subscribe to host window size changes for this dialog. Callbacks run from
/// the resize refit idle, after `update_stage_content_width` and the height
/// settle, so a drag reflows the slot rows, picker margins and preview header
/// on the same frame instead of waiting for a separate 120 ms poll.
#[allow(dead_code)]
pub fn on_dialog_host_resize(dialog: &adw::Dialog, callback: impl Fn(i32, i32) + 'static) {
    HOST_RESIZE_LISTENERS.with(|slot| {
        let mut entries = slot.borrow_mut();
        entries.retain(|(watched, _)| watched.upgrade().is_some());
        entries.push((dialog.downgrade(), Rc::new(callback)));
    });
}

fn notify_dialog_host_resize(dialog: &adw::Dialog) {
    let Some(window) = dialog_window(dialog) else {
        return;
    };
    notify_dialog_host_resize_values(dialog, window.width(), window.height());
}

fn notify_dialog_host_resize_values(dialog: &adw::Dialog, width: i32, height: i32) {
    let callbacks: Vec<HostResizeListener> = HOST_RESIZE_LISTENERS.with(|slot| {
        let mut entries = slot.borrow_mut();
        entries.retain(|(watched, _)| watched.upgrade().is_some());
        entries
            .iter()
            .filter(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
            .map(|(_, callback)| callback.clone())
            .collect()
    });
    for callback in callbacks {
        callback(width, height);
    }
}

/// Queue host resize listeners for the next frame. The surface layout
/// report is inside GTK's layout pass, so mutating the widget hierarchy
/// there (re-chunking slot rows, changing flow margins) can re-enter
/// measure/allocate and spin. A one-shot tick callback runs before the
/// frame is drawn, which is still the same frame the user sees, without
/// the reentrancy.
fn queue_dialog_host_resize(dialog: &adw::Dialog, width: i32, height: i32) {
    let (size, queued) = HOST_RESIZE_PENDING.with(|slot| {
        let mut entries = slot.borrow_mut();
        entries.retain(|(watched, _, _)| watched.upgrade().is_some());
        if let Some(entry) = entries
            .iter()
            .find(|(watched, _, _)| watched.upgrade().as_ref() == Some(dialog))
        {
            entry.1.set((width, height));
            (entry.1.clone(), entry.2.clone())
        } else {
            let size = Rc::new(Cell::new((width, height)));
            let queued = Rc::new(Cell::new(false));
            entries.push((dialog.downgrade(), size.clone(), queued.clone()));
            (size, queued)
        }
    });
    if queued.replace(true) {
        return;
    }
    let Some(child) = dialog.child() else {
        queued.set(false);
        notify_dialog_host_resize_values(dialog, width, height);
        return;
    };
    let target = dialog.downgrade();
    child.add_tick_callback(move |_, _| {
        queued.set(false);
        if let Some(dialog) = target.upgrade() {
            let (width, height) = size.get();
            notify_dialog_host_resize_values(&dialog, width, height);
        }
        glib::ControlFlow::Break
    });
}

/// Keep the dialog's content width in the stage the host width calls
/// for, so a wide dialog shows the stock two-stage narrowing a narrow
/// dialog such as About gets for free: floating at its design width,
/// then a bottom sheet at its own width with symmetric side margins
/// (host width minus 60 px) between 450 px and 360 px of host width,
/// then edge to edge at or below 360 px. Staging by content width
/// instead of by CSS margins on the sheet matters: margins on the
/// sheet widget are applied asymmetrically by the bottom sheet
/// allocation in a narrow window, leaving the left margin in place
/// while the right side runs off the window edge and clips the
/// content there.
fn update_stage_content_width(dialog: &adw::Dialog) {
    let host = dialog_host_width(dialog);
    let target = if host <= 360 {
        host
    } else if host <= 450 {
        host - 60
    } else {
        design_width(dialog)
    };
    if dialog.content_width() != target {
        dialog.set_content_width(target);
    }
}

/// Width to measure a dialog's content at: the width the sheet will
/// actually be allocated (see `staged_sheet_width`) once it has a window,
/// its design width before that. Measuring at the design width in a
/// narrow window under-measures pages whose labels wrap taller at the
/// allocated width, which is what made a fresh dialog pin a few pixels
/// short and then jump taller once the allocation based fit took over.
fn dialog_measure_width(dialog: &adw::Dialog) -> i32 {
    match dialog_window(dialog) {
        Some(window) => staged_sheet_width(design_width(dialog), window.width()),
        None => dialog.content_width(),
    }
}

thread_local! {
    static OVERHEAD_LOADED: Cell<bool> = const { Cell::new(false) };
    static CORRECTIONS_LOADED: Cell<bool> = const { Cell::new(false) };
}

/// Load chrome overheads persisted by earlier runs (see
/// `persist_overheads`). Without them the first opening of a dialog in
/// every process pins at the measured natural height, which comes up
/// short, and only settles to the fitting height when the presentation
/// animation ends and the allocation based fit takes over.
fn load_persisted_overheads() {
    if OVERHEAD_LOADED.with(|slot| slot.replace(true)) {
        return;
    }
    let Some(text) = nonsteam_core::config::read_text("ui-overhead.json") else {
        return;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let Some(items) = value.as_array() else {
        return;
    };
    HEIGHT_OVERHEAD_TITLES.with(|slot| {
        let mut entries = slot.borrow_mut();
        for item in items {
            let (Some(title), Some(width), Some(overhead)) = (
                item.get("title").and_then(|value| value.as_str()),
                item.get("width").and_then(|value| value.as_i64()),
                item.get("overhead").and_then(|value| value.as_i64()),
            ) else {
                continue;
            };
            let (width, overhead) = (width as i32, overhead as i32);
            if overhead <= 0 {
                continue;
            }
            if !entries
                .iter()
                .any(|(known_title, known_width, _)| known_title == title && *known_width == width)
            {
                entries.push((title.to_string(), width, overhead));
            }
        }
    });
}

fn persist_overheads() {
    load_persisted_overheads();
    let items: Vec<serde_json::Value> = HEIGHT_OVERHEAD_TITLES.with(|slot| {
        slot.borrow()
            .iter()
            .map(|(title, width, overhead)| {
                serde_json::json!({"title": title, "width": width, "overhead": overhead})
            })
            .collect()
    });
    if items.is_empty() {
        return;
    }
    if let Ok(text) = serde_json::to_string(&items) {
        let _ = nonsteam_core::config::write_config("ui-overhead.json", &text);
    }
}

/// Load fitting-height corrections persisted by earlier runs. A measured
/// natural height comes up a few pixels short of what the content needs
/// at its pinned height, and the correction learned from that overflow
/// is what lets a reopened dialog pin the fitting height on its first
/// frame instead of opening short, showing a scrollbar over content
/// that visibly fits, and jumping taller once the presentation
/// animation ends. Persisting it makes that true for the first opening
/// of a process too, not just later ones.
fn load_persisted_corrections() {
    if CORRECTIONS_LOADED.with(|slot| slot.replace(true)) {
        return;
    }
    let Some(text) = nonsteam_core::config::read_text("ui-corrections.json") else {
        return;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let Some(items) = value.as_array() else {
        return;
    };
    HEIGHT_CORRECTIONS.with(|slot| {
        let mut entries = slot.borrow_mut();
        for item in items {
            let (Some(title), Some(width), Some(natural), Some(needed)) = (
                item.get("title").and_then(|value| value.as_str()),
                item.get("width").and_then(|value| value.as_i64()),
                item.get("natural").and_then(|value| value.as_i64()),
                item.get("needed").and_then(|value| value.as_i64()),
            ) else {
                continue;
            };
            // Entries written before the measured width was part of the
            // key carry no measure field; they stay unloaded because no
            // real measure width matches their zero.
            let measure = item
                .get("measure")
                .and_then(|value| value.as_i64())
                .unwrap_or(0) as i32;
            let (width, natural, needed) = (width as i32, natural as i32, needed as i32);
            if needed <= 0 {
                continue;
            }
            if !entries.iter().any(
                |(known_title, known_width, known_measure, known_natural, _)| {
                    known_title == title
                        && *known_width == width
                        && *known_measure == measure
                        && *known_natural == natural
                },
            ) {
                entries.push((title.to_string(), width, measure, natural, needed));
            }
        }
    });
}

fn persist_corrections() {
    load_persisted_corrections();
    let items: Vec<serde_json::Value> = HEIGHT_CORRECTIONS.with(|slot| {
        slot.borrow()
            .iter()
            .map(|(title, width, measure, natural, needed)| {
                serde_json::json!({
                    "title": title,
                    "width": width,
                    "measure": measure,
                    "natural": natural,
                    "needed": needed,
                })
            })
            .collect()
    });
    if items.is_empty() {
        return;
    }
    if let Ok(text) = serde_json::to_string(&items) {
        let _ = nonsteam_core::config::write_config("ui-corrections.json", &text);
    }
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
    let window = dialog_window(dialog);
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

/// Whether an `AdwNavigationView` inside this dialog is mid page transition.
/// A transition allocates both the outgoing and the incoming page at once,
/// while at rest only the visible page has an allocation, so more than one
/// allocated navigation page means the slide is still playing. The fit watch
/// uses this to stay alive until the transition ends: on a pop, the measured
/// height still describes the outgoing page for the whole slide, and a watch
/// that stops early leaves the sheet at the outgoing page's height forever.
fn navigation_transitioning(dialog: &adw::Dialog) -> bool {
    fn pages_allocated(widget: &gtk::Widget) -> usize {
        let mut count = 0;
        let mut stack = vec![widget.clone()];
        while let Some(node) = stack.pop() {
            if node.clone().downcast::<adw::NavigationPage>().is_ok() && node.width() > 0 {
                count += 1;
                continue;
            }
            let mut current = node.first_child();
            while let Some(child) = current {
                stack.push(child.clone());
                current = child.next_sibling();
            }
        }
        count
    }
    let Some(child) = dialog.child() else {
        return false;
    };
    let mut stack = vec![child];
    while let Some(widget) = stack.pop() {
        if let Ok(navigation) = widget.clone().downcast::<adw::NavigationView>() {
            if pages_allocated(navigation.upcast_ref::<gtk::Widget>()) > 1 {
                return true;
            }
            continue;
        }
        let mut current = widget.first_child();
        while let Some(node) = current {
            stack.push(node.clone());
            current = node.next_sibling();
        }
    }
    false
}

fn for_each_scroller(dialog: &adw::Dialog, mut visit: impl FnMut(&gtk::ScrolledWindow)) {
    let Some(child) = dialog.child() else {
        return;
    };
    let mut stack = vec![child];
    while let Some(widget) = stack.pop() {
        if let Ok(scroller) = widget.clone().downcast::<gtk::ScrolledWindow>() {
            visit(&scroller);
        }
        let mut current = widget.first_child();
        while let Some(node) = current {
            stack.push(node.clone());
            current = node.next_sibling();
        }
    }
}

/// The expander revealer mid animation inside this dialog, if any. A
/// revealer counts as animating while its target state disagrees with its
/// settled state, which is exactly the animation's duration. Only revealers
/// belonging to an `AdwExpanderRow` count: dialogs also carry header and
/// footer revealers whose short presentation fades are not height changes
/// anyone should chase.
fn animating_expander_revealer(dialog: &adw::Dialog) -> Option<gtk::Revealer> {
    let child = dialog.child()?;
    let mut stack = vec![child];
    while let Some(widget) = stack.pop() {
        if let Ok(revealer) = widget.clone().downcast::<gtk::Revealer>() {
            let target = revealer.property::<bool>("reveal-child");
            let settled = revealer.property::<bool>("child-revealed");
            if target != settled
                && let Some(revealer_child) = revealer.child()
                && revealer_child
                    .ancestor(adw::ExpanderRow::static_type())
                    .is_some()
            {
                return Some(revealer);
            }
        }
        let mut current = widget.first_child();
        while let Some(node) = current {
            stack.push(node.clone());
            current = node.next_sibling();
        }
    }
    None
}

fn expander_revealer_animating(dialog: &adw::Dialog) -> bool {
    animating_expander_revealer(dialog).is_some()
}

/// Run `callback` when the expander reveal animation in `dialog` has
/// finished, driven by GtkRevealer's own `child-revealed` signal rather than
/// a guessed timeout. If no revealer is animating once the current property
/// change has settled, the callback runs immediately.
pub fn when_expander_settled(dialog: &adw::Dialog, callback: impl FnOnce() + 'static) {
    let dialog = dialog.clone();
    let callback: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(Some(Box::new(callback)));
    glib::idle_add_local_once(move || {
        let Some(revealer) = animating_expander_revealer(&dialog) else {
            if let Some(callback) = callback.borrow_mut().take() {
                callback();
            }
            return;
        };
        revealer.connect_child_revealed_notify(move |revealer| {
            let target = revealer.property::<bool>("reveal-child");
            if target == revealer.is_child_revealed()
                && let Some(callback) = callback.borrow_mut().take()
            {
                callback();
            }
        });
    });
}

/// How much taller than its viewport the tallest scroller inside the dialog
/// reports its content to be. Zero while nothing is allocated yet, which
/// keeps the pre-present fit on the plain measured height.
fn scroller_overflow(dialog: &adw::Dialog) -> i32 {
    let mut overflow = 0;
    for_each_scroller(dialog, |scroller| {
        let adjustment = scroller.vadjustment();
        if adjustment.page_size() > 0.0 {
            let missing = (adjustment.upper() - adjustment.page_size()).ceil() as i32;
            overflow = overflow.max(missing.max(0));
        }
    });
    overflow
}

/// Make every scroller inside the dialog report its full natural height to
/// containers. A preferences page scroller with propagate-natural-height
/// off contributes its current allocation to its parent's measure instead
/// of its content height, which is how a sheet ends up a few pixels short
/// of what its own content needs and shows a scrollbar on hover over
/// content that visibly fits.
fn propagate_natural_height(dialog: &adw::Dialog) {
    for_each_scroller(dialog, |scroller| {
        scroller.set_propagate_natural_height(true);
    });
}

/// Height the sheet should aim for: what its content asks for, never below a
/// floor another page asked to hold, corrected by whatever a scroller inside
/// still overflows at the pinned height, and capped to what the window can
/// show. The correction is a ratchet keyed by the measured natural height:
/// pinning to natural plus the observed overflow lands on the fixed point
/// where the overflow reads zero, and it stays there because the learned
/// height is reused while the content measures the same.
/// Correction learned for a measured natural height: this instance's own
/// overflow lesson first, then the by-title one earlier instances (and
/// earlier runs, see `load_persisted_corrections`) left behind.
fn learned_correction(dialog: &adw::Dialog, natural: i32, measure_width: i32) -> Option<i32> {
    HEIGHT_NEEDED
        .with(|slot| {
            slot.borrow()
                .iter()
                .find(|(watched, known_measure, key, _)| {
                    *known_measure == measure_width
                        && *key == natural
                        && watched.upgrade().as_ref() == Some(dialog)
                })
                .map(|entry| entry.3)
        })
        .or_else(|| {
            let title = dialog.title().to_string();
            let content_width = design_width(dialog);
            HEIGHT_CORRECTIONS.with(|slot| {
                slot.borrow()
                    .iter()
                    .find(|(t, width, known_measure, key, _)| {
                        *t == title
                            && *width == content_width
                            && *known_measure == measure_width
                            && *key == natural
                    })
                    .map(|entry| entry.4)
            })
        })
}

/// Height to pin when a presentation starts, from measures only: the
/// natural height at the allocated sheet width, corrected by whatever
/// was learned for exactly that measure. Unlike the allocation based
/// wanted height this value does not move while allocations catch up,
/// so pinning it once and freezing it for the rest of the presentation
/// shows the fitting height (with its whitespace and no scrollbar)
/// from the first frame instead of opening short and jumping taller
/// when the stock animation ends.
fn presenting_pin_height(dialog: &adw::Dialog) -> Option<i32> {
    load_persisted_corrections();
    let natural = dialog_natural_height(dialog);
    if natural <= 0 {
        return None;
    }
    let corrected =
        natural.max(learned_correction(dialog, natural, dialog_measure_width(dialog)).unwrap_or(0));
    Some(
        corrected
            .max(dialog_height_floor(dialog))
            .min(dialog_height_cap(dialog)),
    )
}

fn dialog_wanted_height(dialog: &adw::Dialog) -> i32 {
    load_persisted_corrections();
    let measure_width = dialog_measure_width(dialog);
    let natural = dialog_natural_height(dialog);
    if natural > 0 {
        let target = dialog_height_target(dialog);
        // Only learn from an overflow measured at the pinned height once the
        // allocation has caught up with that pin. Several fit calls in the
        // same tick would otherwise each add the same overflow again on a
        // stale allocation and overshoot by a multiple of it.
        let allocated = dialog.child().map(|child| child.height()).unwrap_or(0);
        if target > 0 && (allocated - target).abs() <= 2 {
            let overflow = scroller_overflow(dialog);
            if overflow > 0 {
                let needed = target + overflow;
                HEIGHT_NEEDED.with(|slot| {
                    let mut entries = slot.borrow_mut();
                    entries.retain(|(watched, _, _, _)| watched.upgrade().is_some());
                    let existing = entries.iter_mut().find(|(watched, known_measure, key, _)| {
                        *known_measure == measure_width
                            && *key == natural
                            && watched.upgrade().as_ref() == Some(dialog)
                    });
                    match existing {
                        Some(entry) => {
                            if needed > entry.3 {
                                entry.3 = needed;
                            }
                        }
                        None => {
                            entries.retain(|(watched, _, _, _)| {
                                watched.upgrade().as_ref() != Some(dialog)
                            });
                            entries.push((dialog.downgrade(), measure_width, natural, needed));
                        }
                    }
                });
                // Remember it beyond this instance too, keyed by title, so
                // the next opening of the same dialog pins the fitting
                // height on the first frame instead of jumping taller right
                // after the presentation animation (see HEIGHT_CORRECTIONS).
                let title = dialog.title().to_string();
                let content_width = design_width(dialog);
                let mut correction_changed = false;
                HEIGHT_CORRECTIONS.with(|slot| {
                    let mut entries = slot.borrow_mut();
                    match entries
                        .iter_mut()
                        .find(|(t, width, known_measure, key, _)| {
                            *t == title
                                && *width == content_width
                                && *known_measure == measure_width
                                && *key == natural
                        }) {
                        Some(entry) => {
                            if needed > entry.4 {
                                entry.4 = needed;
                                correction_changed = true;
                            }
                        }
                        None => {
                            if entries.len() >= 128 {
                                entries.remove(0);
                            }
                            entries.push((title, content_width, measure_width, natural, needed));
                            correction_changed = true;
                        }
                    }
                });
                if correction_changed {
                    persist_corrections();
                }
            }
        }
    }
    let learned = learned_correction(dialog, natural, measure_width);
    let direct = scroller_needed_height(dialog);
    let fitted = match direct {
        // Once the chrome overhead is known, overhead plus the current
        // content upper bound is the fitting height, full stop: it is the
        // same value at every allocation and after every transition path,
        // unlike the measured natural height and the learned corrections,
        // which fluctuate with how labels happened to wrap at measure time.
        Some(direct) => direct,
        None => natural.max(learned.unwrap_or(0)),
    };
    fitted
        .max(dialog_height_floor(dialog))
        .min(dialog_height_cap(dialog))
}

/// Height at which the tallest scroller inside the dialog fits without
/// overflowing: the fixed chrome outside that scroller plus its content
/// upper bound. The chrome readout (allocated sheet height minus the
/// scroller's own allocation) is only meaningful while the scroller is
/// stretched over its viewport: overflowing, or filling its parent
/// exactly. When the content is shorter than the viewport the scroller
/// sits at its natural height with empty space below it inside the page,
/// and the readout would include that empty space. So the chrome is
/// measured at stretched moments and remembered; it is structural (same
/// header and footer at every content state), and it is only stored at
/// steady moments (no reveal, navigation or height animation running),
/// where the readout cannot be a mid-animation transient. Returns None
/// until a readout has been stored, leaving the caller on the measured
/// height plus any learned correction.
fn scroller_needed_height(dialog: &adw::Dialog) -> Option<i32> {
    load_persisted_overheads();
    let child_allocated = dialog.child().map(|child| child.height()).unwrap_or(0);
    if child_allocated <= 0 {
        return None;
    }
    let mut max_upper = 0;
    let mut stretched_overhead: Option<(i32, i32)> = None;
    for_each_scroller(dialog, |scroller| {
        let allocated = scroller.height();
        if allocated <= 0 {
            return;
        }
        let adjustment = scroller.vadjustment();
        if adjustment.page_size() <= 0.0 || adjustment.upper() <= 0.0 {
            return;
        }
        let upper = adjustment.upper().ceil() as i32;
        max_upper = max_upper.max(upper);
        let overflowing = adjustment.upper() > adjustment.page_size();
        let fills_parent = scroller
            .parent()
            .map(|parent| parent.height() == allocated)
            .unwrap_or(false);
        if overflowing || fills_parent {
            let overhead = child_allocated - allocated;
            if stretched_overhead.is_none_or(|(best_upper, _)| upper > best_upper) {
                stretched_overhead = Some((upper, overhead));
            }
        }
    });
    let steady = !expander_revealer_animating(dialog)
        && !navigation_transitioning(dialog)
        && !height_animation_playing(dialog);
    let known_overhead = HEIGHT_OVERHEAD
        .with(|slot| {
            slot.borrow()
                .iter()
                .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
                .map(|entry| entry.1)
        })
        .or_else(|| {
            let title = dialog.title().to_string();
            let content_width = design_width(dialog);
            HEIGHT_OVERHEAD_TITLES.with(|slot| {
                slot.borrow()
                    .iter()
                    .find(|(t, width, _)| *t == title && *width == content_width)
                    .map(|entry| entry.2)
            })
        });
    let overhead = if steady {
        match stretched_overhead {
            Some((_, overhead)) => {
                HEIGHT_OVERHEAD.with(|slot| {
                    let mut entries = slot.borrow_mut();
                    entries.retain(|(watched, _)| watched.upgrade().is_some());
                    match entries
                        .iter_mut()
                        .find(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
                    {
                        Some(entry) => entry.1 = overhead,
                        None => entries.push((dialog.downgrade(), overhead)),
                    }
                });
                let title = dialog.title().to_string();
                let content_width = design_width(dialog);
                let mut overhead_changed = false;
                HEIGHT_OVERHEAD_TITLES.with(|slot| {
                    let mut entries = slot.borrow_mut();
                    match entries
                        .iter_mut()
                        .find(|(t, width, _)| *t == title && *width == content_width)
                    {
                        Some(entry) => {
                            if entry.2 != overhead {
                                entry.2 = overhead;
                                overhead_changed = true;
                            }
                        }
                        None => {
                            entries.push((title, content_width, overhead));
                            overhead_changed = true;
                        }
                    }
                });
                if overhead_changed {
                    persist_overheads();
                }
                Some(overhead)
            }
            None => known_overhead,
        }
    } else {
        // A transition or height animation changes allocations frame by
        // frame; feeding the live chrome readout back into the wanted height
        // retargets the animation every tick (the dialog visibly grows in
        // small linear steps). Use only the stored overhead until steady.
        known_overhead
    };
    match overhead {
        Some(overhead) if max_upper > 0 => Some(overhead + max_upper),
        _ => None,
    }
}

/// Whether a sheet height animation is currently playing for this dialog.
fn height_animation_playing(dialog: &adw::Dialog) -> bool {
    HEIGHT_ANIMATIONS.with(|slot| {
        slot.borrow().iter().any(|(watched, animation)| {
            watched.upgrade().as_ref() == Some(dialog)
                && animation.state() == adw::AnimationState::Playing
        })
    })
}

/// Move the sheet straight to its wanted height. A window resize is itself
/// the motion the user is driving, so anything else would only trail behind
/// the window edge (and a maximise is a jump anyway).
fn settle_dialog_height_instant(dialog: &adw::Dialog) {
    // A resize that lands during the stock presentation must not step
    // the sheet height underneath the slide either: the presentation
    // pin (or the frozen height) stands until the animation is done,
    // then the fit watch settles to the new wanted height as usual.
    if dialog_presenting(dialog) {
        return;
    }
    if let Some(window) = dialog_window(dialog) {
        let size = (window.width(), window.height());
        let changed = RESIZE_LAST_SIZE.with(|slot| {
            let mut entries = slot.borrow_mut();
            entries.retain(|(watched, _, _)| watched.upgrade().is_some());
            match entries
                .iter_mut()
                .find(|(watched, _, _)| watched.upgrade().as_ref() == Some(dialog))
            {
                Some(entry) => {
                    let changed = entry.1 != size.0 || entry.2 != size.1;
                    entry.1 = size.0;
                    entry.2 = size.1;
                    changed
                }
                None => {
                    entries.push((dialog.downgrade(), size.0, size.1));
                    true
                }
            }
        });
        if !changed {
            return;
        }
    }
    let natural = dialog_wanted_height(dialog);
    if natural <= 0 {
        return;
    }
    stop_height_animation(dialog);
    if dialog.content_height() != natural {
        dialog.set_content_height(natural);
        log_dialog_fit(dialog, natural, false);
    }
}

/// Pin the sheet to its wanted height right now, without animating and
/// without the window-size guard of the resize path. For a page that is
/// about to slide in: the sheet is then already at the incoming page's
/// height on the first frame of the transition, so the whole page,
/// including the loading spinner low in the results area, is in bounds
/// from the start instead of being revealed only as the height animation
/// catches up.
pub fn fit_dialog_now(dialog: &adw::Dialog) {
    if dialog_presenting(dialog) {
        return;
    }
    let natural = dialog_wanted_height(dialog);
    if natural <= 0 {
        return;
    }
    stop_height_animation(dialog);
    if dialog.content_height() != natural {
        dialog.set_content_height(natural);
        log_dialog_fit(dialog, natural, false);
    }
}

/// Queue one instant refit for the next idle turn, coalescing the stream of
/// size reports a window drag produces into one refit per frame.
fn schedule_dialog_resize_refit(dialog: &adw::Dialog) {
    let already = RESIZE_PENDING.with(|slot| {
        let mut pending = slot.borrow_mut();
        pending.retain(|watched| watched.upgrade().is_some());
        if pending
            .iter()
            .any(|watched| watched.upgrade().as_ref() == Some(dialog))
        {
            return true;
        }
        pending.push(dialog.downgrade());
        false
    });
    if already {
        return;
    }
    let mut target = Some(dialog.downgrade());
    glib::idle_add_local(move || {
        let Some(target) = target.take() else {
            return glib::ControlFlow::Break;
        };
        let Some(dialog) = target.upgrade() else {
            RESIZE_PENDING.with(|slot| {
                slot.borrow_mut()
                    .retain(|watched| watched.upgrade().is_some());
            });
            return glib::ControlFlow::Break;
        };
        RESIZE_PENDING.with(|slot| {
            slot.borrow_mut()
                .retain(|watched| watched.upgrade().as_ref() != Some(&dialog));
        });
        if dialog_presenting(&dialog) {
            return glib::ControlFlow::Break;
        }
        update_stage_content_width(&dialog);
        settle_dialog_height_instant(&dialog);
        notify_dialog_host_resize(&dialog);
        glib::ControlFlow::Break
    });
}

/// Follow the size of the window the sheet lives in. The cap in
/// `dialog_wanted_height` is read from that window, so a height fitted into
/// a small window stayed pinned there after the window grew (the sheet only
/// ever came down, clipped by the host, and never went back up). Watching
/// the window size refits in both directions: up to the natural height of
/// the content once the window can show it, and down to the cap when the
/// window shrinks past it.
fn arm_dialog_resize_watcher(dialog: &adw::Dialog) {
    let already = RESIZE_WATCHED.with(|slot| {
        let mut watched = slot.borrow_mut();
        watched.retain(|entry| entry.upgrade().is_some());
        if watched
            .iter()
            .any(|entry| entry.upgrade().as_ref() == Some(dialog))
        {
            return true;
        }
        watched.push(dialog.downgrade());
        false
    });
    if already {
        return;
    }
    DESIGN_WIDTHS.with(|slot| {
        let mut entries = slot.borrow_mut();
        entries.retain(|(watched, _)| watched.upgrade().is_some());
        if !entries
            .iter()
            .any(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
        {
            entries.push((dialog.downgrade(), dialog.content_width()));
        }
    });
    update_stage_content_width(dialog);
    if let Some(window) = dialog_window(dialog) {
        connect_dialog_resize_handlers(dialog, &window);
        return;
    }
    // Dialogs are fitted while they are built, before they are presented,
    // so the window ancestor does not exist yet. Arm on the first map,
    // which is when the sheet joins the window it lives in.
    let target = dialog.downgrade();
    dialog.connect_map(move |_| {
        let Some(dialog) = target.upgrade() else {
            return;
        };
        #[cfg(debug_assertions)]
        if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
            println!(
                "RESIZE-ARM map title={:?} window={}",
                dialog.title().to_string(),
                dialog_window(&dialog).is_some()
            );
        }
        if let Some(window) = dialog_window(&dialog) {
            connect_dialog_resize_handlers(&dialog, &window);
        }
    });
}

/// Fallback size watcher for backends whose surface layout signal does not
/// report every toplevel resize. The sheet then kept the height fitted into
/// the old window after the window grew, scrollbar included, even though the
/// surface handler was connected. Polling the window size while the sheet is
/// open costs two integer compares per tick at the same 120 ms cadence as
/// the content settle poll, and stops on the dialog's own `closed` signal.
fn start_window_size_poll(dialog: &adw::Dialog) {
    let already = WINDOW_POLL_WATCHED.with(|slot| {
        let mut watched = slot.borrow_mut();
        watched.retain(|entry| entry.upgrade().is_some());
        if watched
            .iter()
            .any(|entry| entry.upgrade().as_ref() == Some(dialog))
        {
            return true;
        }
        watched.push(dialog.downgrade());
        false
    });
    if already {
        return;
    }
    let closed = Rc::new(Cell::new(false));
    let closed_flag = closed.clone();
    dialog.connect_closed(move |_| closed_flag.set(true));
    let target = dialog.downgrade();
    let mut last_size: Option<(i32, i32)> = None;
    glib::timeout_add_local(Duration::from_millis(120), move || {
        if closed.get() {
            return glib::ControlFlow::Break;
        }
        let Some(dialog) = target.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if let Some(window) = dialog_window(&dialog) {
            if dialog_presenting(&dialog) {
                // Leave last_size untouched so the first tick after the
                // presentation schedules the deferred refit instead of
                // swallowing this size change.
                return glib::ControlFlow::Continue;
            }
            let size = (window.width(), window.height());
            if last_size.is_some_and(|last| last != size) {
                schedule_dialog_resize_refit(&dialog);
                queue_dialog_host_resize(&dialog, size.0, size.1);
            }
            last_size = Some(size);
        }
        glib::ControlFlow::Continue
    });
}

fn connect_dialog_resize_handlers(dialog: &adw::Dialog, window: &gtk::Window) {
    update_stage_content_width(dialog);
    start_window_size_poll(dialog);
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        println!(
            "RESIZE-ARM handlers title={:?} window_h={}",
            dialog.title().to_string(),
            window.height()
        );
    }
    // `width` and `height` on a widget are accessors over the allocation,
    // not GObject properties, so no notify signal ever fires for them, and
    // the old allocation signal is gone in GTK4. The layout signal on the
    // window surface is the resize report a toplevel resize produces.
    let Some(surface) = window.surface() else {
        return;
    };
    let handler_ids = Rc::new(RefCell::new(Vec::new()));
    let target = dialog.downgrade();
    let handler = surface.connect_layout(move |_, width, height| {
        if let Some(dialog) = target.upgrade() {
            #[cfg(windows)]
            {
                // The Windows modal resize loop can starve GLib idle
                // callbacks, so apply the height in this same layout report
                // instead of waiting for idle; the RESIZE_LAST_SIZE guard
                // keeps this from looping on our own pins.
                if !dialog_presenting(&dialog) {
                    update_stage_content_width(&dialog);
                    settle_dialog_height_instant(&dialog);
                }
            }
            schedule_dialog_resize_refit(&dialog);
            // Queue the layout listeners for the next frame tick instead of
            // running them inside this layout report: re-chunking rows or
            // changing flow margins during layout re-enters measure and can
            // spin the frame loop until the dialog stops reacting.
            queue_dialog_host_resize(&dialog, width, height);
        }
    });
    handler_ids.borrow_mut().push(handler);
    // The window outlives the sheet, so its handlers would otherwise hold
    // the closed dialog (and stack up) for every dialog ever opened.
    let handler_ids = Rc::clone(&handler_ids);
    dialog.connect_closed(move |_| {
        for handler in handler_ids.borrow_mut().drain(..) {
            surface.disconnect(handler);
        }
    });
    #[cfg(windows)]
    if let Some(content) = dialog.child() {
        // Follow the window size on every frame as well: the Windows resize
        // loop drains frames continuously even when the 120 ms poll and idle
        // refit run late, so the sheet keeps pace with the window edge.
        let target = dialog.downgrade();
        let last_size = Rc::new(Cell::new((window.width(), window.height())));
        content.add_tick_callback(move |_, _| {
            if let Some(dialog) = target.upgrade()
                && let Some(window) = dialog_window(&dialog)
            {
                let size = (window.width(), window.height());
                if size.0 > 0 && size != last_size.get() {
                    last_size.set(size);
                    if !dialog_presenting(&dialog) {
                        update_stage_content_width(&dialog);
                        settle_dialog_height_instant(&dialog);
                    }
                    schedule_dialog_resize_refit(&dialog);
                    queue_dialog_host_resize(&dialog, size.0, size.1);
                }
            }
            glib::ControlFlow::Continue
        });
    }
}

/// Height the dialog is heading for: the end value of a running animation,
/// otherwise the height it currently has pinned (or -1 while unpinned).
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

/// Stop a running height animation without jumping: the sheet stays at the
/// height the animation had reached in its last frame.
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

thread_local! {
    /// Dialogs with a running fit watch. Repeated fit calls (open, status
    /// probe, expander toggle) reuse the existing watch instead of stacking
    /// several 60 Hz measuring loops on one dialog, which froze the UI for a
    /// moment and made the sheet height wobble.
    static FIT_WATCHES: RefCell<Vec<glib::WeakRef<adw::Dialog>>> =
        const { RefCell::new(Vec::new()) };
}

/// Fit a dialog whose content changed after it was shown. Adw.Dialog measures
/// its child once, so content that lands later (artwork cards, a group that
/// became visible, a page the flow returned to) only reports its real
/// natural height after the following layout passes: fit now, then keep
/// watching while the content settles. The watch runs at frame rate. An
/// expander reveal is followed by pinning the sheet to the current wanted
/// height on every tick, so it tracks the reveal exactly. Everything else,
/// notably navigation page
/// transitions, is animated smoothly by the settle itself. The watch stops
/// as soon as the wanted height has been stable and pinned, so it costs
/// nothing once the dialog is settled. The first fit also arms the window
/// size watcher, so the sheet keeps following the window it lives in
/// afterwards (see `arm_dialog_resize_watcher`).
/// Stop any pending content-height watch or animation for this dialog and
/// leave it at its current height. Used when a navigation step inside a
/// dialog must not change the sheet size (the edit artwork picker keeps the
/// same dialog height on both pages).
pub fn pin_dialog_height(dialog: &adw::Dialog) {
    FIT_WATCHES.with(|slot| {
        slot.borrow_mut().retain(|watched| {
            watched.upgrade().is_some() && watched.upgrade().as_ref() != Some(dialog)
        });
    });
    stop_height_animation(dialog);
}

pub fn fit_dialog_to_content_later(dialog: &adw::Dialog) {
    arm_dialog_resize_watcher(dialog);
    propagate_natural_height(dialog);
    // An unpinned sheet gets its first height right away. A pinned one is
    // steered by the frame-rate watch below.
    if dialog.content_height() < 0 {
        settle_dialog_height(dialog);
    }
    let already_watching = FIT_WATCHES.with(|slot| {
        let mut list = slot.borrow_mut();
        list.retain(|watched| watched.upgrade().is_some());
        if list
            .iter()
            .any(|watched| watched.upgrade().as_ref() == Some(dialog))
        {
            true
        } else {
            list.push(dialog.downgrade());
            false
        }
    });
    if already_watching {
        return;
    }
    // Preferences has no navigation pages, so its watch can stop as soon as
    // the height settles; the 22-check minimum only exists to outlive a
    // navigation page transition.
    let min_checks = if dialog.is::<adw::PreferencesDialog>() {
        4
    } else {
        22
    };
    let watched = dialog.clone();
    let mut settled = 0u32;
    let mut checks = 0u32;
    glib::timeout_add_local(Duration::from_millis(16), move || {
        checks += 1;
        let wanted = dialog_wanted_height(&watched);
        if wanted != dialog_height_target(&watched) {
            // One settle path for every tick: normally it animates or
            // retargets, during an expander reveal it heads for the
            // reveal's final height once and then leaves the running
            // animation alone, so no cadence limiting is needed.
            settle_dialog_height(&watched);
            settled = 0;
        } else {
            settled += 1;
        }
        if navigation_transitioning(&watched) || dialog_presenting(&watched) {
            settled = 0;
        }
        // The 22-check minimum (about 350 ms) outlives a navigation page
        // transition. On a pop the measured height describes the outgoing
        // page until the slide ends, so a watch allowed to stop after two
        // stable ticks would leave the sheet at the outgoing height for good.
        if (settled >= 2 && checks >= min_checks) || checks >= 90 {
            FIT_WATCHES.with(|slot| {
                slot.borrow_mut().retain(|entry| {
                    entry.upgrade().is_some() && entry.upgrade().as_ref() != Some(&watched)
                });
            });
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// Move a dialog to the height its content needs. While an expander reveal
/// is playing, the sheet is pinned to the current wanted height on every
/// watch tick, so it tracks the reveal exactly instead of running its own
/// animation curve on top of it (which made the two disagree mid-flight
/// and read as the sheet sinking past its target while shrinking, worst in
/// bottom sheets where the sheet edge and the content move together). In
/// every other case, notably navigation page transitions and content that
/// lands at once, the change is animated over 200 ms, so the sheet grows or
/// shrinks smoothly instead of teleporting. A running animation is
/// retargeted from its current frame, never restarted.
fn settle_dialog_height(dialog: &adw::Dialog) {
    let natural = dialog_wanted_height(dialog);
    if natural <= 0 {
        return;
    }
    if expander_revealer_animating(dialog) {
        // Follow the reveal frame by frame: pin to the wanted height right
        // now (overhead plus the current scroller upper bound) on every
        // watch tick. The sheet height then equals the content height at
        // every frame, so the reveal and the sheet move as one motion with
        // nothing to overshoot or sink past its target, in centered
        // dialogs and in bottom sheets alike. Animating the sheet on its
        // own curve toward a predicted final height instead made the two
        // curves disagree mid-flight, which read as the sheet sinking
        // while shrinking.
        stop_height_animation(dialog);
        if dialog.content_height() != natural {
            dialog.set_content_height(natural);
            log_dialog_fit(dialog, natural, false);
        }
        return;
    }
    if dialog_presenting(dialog) {
        // The stock presentation animation is the only motion allowed right
        // now. An unpinned sheet gets its fitting height pinned once,
        // before the first frame, and so does a sheet libadwaita already
        // allocated a height for during presenting: that allocation is
        // measured at the design width and comes up short in a narrow
        // window, so freezing it would leave the short height (and its
        // scrollbar) on screen for the whole slide and then jump. The
        // pin in the first moments is from measures, which do not move
        // as the allocation catches up, so it lands on the same value
        // every tick. Only after that initial window does the freeze
        // apply: corrections that land later (a texture arriving mid
        // slide, overhead readouts flipping between measures) would step
        // the sheet height down and back up underneath the slide, which
        // reads as the dialog jittering while it animates in. The fit
        // watch stays alive through the presentation, so anything frozen
        // here settles normally once the stock animation is done.
        // The stock presentation animation is the only motion allowed right
        // now. The first settle during the presentation pins the height
        // once, from measures only (see `presenting_pin_height`), which
        // already includes the learned correction, so the sheet shows
        // its fitting height, whitespace and no scrollbar, from the
        // first frame instead of opening at libadwaita's short measure
        // and jumping taller when the animation ends. After that pin
        // the height is frozen for the rest of the presentation:
        // corrections that land while the allocation is still catching
        // up (overhead readouts flipping between measures, a texture
        // arriving mid slide) would otherwise step the sheet height
        // down and back up underneath the slide, which reads as the
        // dialog jittering while it animates in. The fit watch stays
        // alive through the presentation, so anything frozen here
        // settles normally once the stock animation is done.
        let already_pinned = PRESENTATION_PINNED.with(|slot| {
            slot.borrow()
                .iter()
                .any(|(watched, _)| watched.upgrade().as_ref() == Some(dialog))
        });
        if already_pinned {
            return;
        }
        // Before the first allocation the measures are not settled yet
        // (a preferences page measures taller before it is laid out), so
        // wait for the allocation the presentation itself produces and
        // pin from the measures taken at that point, a frame or two in.
        if dialog.child().map(|child| child.height()).unwrap_or(0) <= 0 {
            return;
        }
        let Some(pin) = presenting_pin_height(dialog) else {
            return;
        };
        stop_height_animation(dialog);
        if dialog.content_height() != pin {
            dialog.set_content_height(pin);
            log_dialog_fit(dialog, pin, false);
        }
        PRESENTATION_PINNED.with(|slot| {
            let mut entries = slot.borrow_mut();
            entries.retain(|(watched, _)| watched.upgrade().is_some());
            entries.push((dialog.downgrade(), pin));
        });
        return;
    }
    if navigation_transitioning(dialog) {
        // A page slide is already the motion. Animating the sheet height
        // underneath it reads as the dialog slowly growing after the slide
        // starts, so take the incoming page's height in the same frame.
        stop_height_animation(dialog);
        if dialog.content_height() != natural {
            dialog.set_content_height(natural);
            log_dialog_fit(dialog, natural, false);
        }
        return;
    }
    if retarget_height_animation(dialog, natural) {
        return;
    }
    let current = dialog.content_height();
    if dialog.is_mapped() && current > 0 && (natural - current).abs() >= HEIGHT_ANIMATION_MIN_DELTA
    {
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
        if dialog.content_height() != natural {
            dialog.set_content_height(natural);
            log_dialog_fit(dialog, natural, false);
        }
    }
}
