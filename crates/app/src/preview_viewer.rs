//! Bazaar-style artwork viewer, opened from the variant picker.
//!
//! The reference behaviour is Bazaar's screenshot page: a dark full-bleed
//! view with the image fitted in the middle, OSD boxes overlaid at the
//! bottom (navigation and copy on the left, caption in the middle, zoom
//! controls on the right), a back button in the top-left corner, zoom and
//! pan with the mouse wheel, pinch and drag, and keyboard shortcuts for
//! navigation, zoom and copying the image.

use adw::prelude::*;
use gtk::gdk::prelude::*;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crate::artwork_ui::{PreviewItem, slot_label};
use crate::i18n::tr;
use crate::ui_common;
use crate::zoom_view::ZoomView;

type LoadPageFn = Rc<dyn Fn(usize)>;

#[derive(Clone)]
struct ViewerPage {
    overlay: gtk::Overlay,
    zoom: ZoomView,
    url: String,
    loaded: Rc<Cell<bool>>,
    loading: Rc<Cell<bool>>,
    show_spinner: Rc<Cell<bool>>,
    attempts: Rc<Cell<u32>>,
}

fn caption_text(item: &PreviewItem, index: usize, len: usize) -> String {
    if item.dimensions.is_empty() {
        format!("{} · {} / {}", item.title, index + 1, len)
    } else {
        format!(
            "{} · {} · {} / {}",
            item.title,
            item.dimensions,
            index + 1,
            len
        )
    }
}

pub(crate) fn open_preview_dialog(
    parent: &adw::Dialog,
    key: &str,
    items: Vec<PreviewItem>,
    start_index: usize,
    on_use: Rc<dyn Fn(String)>,
    on_view_change: Rc<dyn Fn(usize)>,
) -> adw::Dialog {
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        println!(
            "PREVIEW-VIEWER open key={key} items={} start={start_index}",
            items.len()
        );
    }
    let builder = crate::ui_builder("preview");
    let dialog: adw::Dialog = builder.object("preview_dialog").expect("preview dialog");
    // Record the blueprint width before anything is appended, like the
    // picker does, so staged-width calculations never chase the live
    // allocation this viewer grows into.
    ui_common::register_dialog_design_width(&dialog, 1100);
    let toast: adw::ToastOverlay = builder.object("preview_toast").expect("preview toast");
    let back_button: gtk::Button = builder.object("back_button").expect("back button");
    let use_button: gtk::Button = builder.object("use_button").expect("use button");
    let preview_overlay: gtk::Overlay = builder.object("preview_overlay").expect("preview overlay");
    let carousel: adw::Carousel = builder
        .object("preview_carousel")
        .expect("preview carousel");
    let navigation_controls: gtk::Box = builder
        .object("navigation_controls")
        .expect("navigation controls");
    let previous_button: gtk::Button = builder.object("previous_button").expect("previous");
    let next_button: gtk::Button = builder.object("next_button").expect("next");
    let copy_button: gtk::Button = builder.object("copy_button").expect("copy image");
    let caption_revealer: gtk::Revealer = builder
        .object("caption_revealer")
        .expect("caption revealer");
    let caption_label: gtk::Label = builder.object("caption_label").expect("caption");
    let reset_revealer: gtk::Revealer = builder.object("reset_revealer").expect("reset revealer");
    let reset_button: gtk::Button = builder.object("reset_zoom_button").expect("reset zoom");
    let zoom_out_button: gtk::Button = builder.object("zoom_out_button").expect("zoom out");
    let zoom_in_button: gtk::Button = builder.object("zoom_in_button").expect("zoom in");

    dialog.set_title(&slot_label(key));
    back_button.set_tooltip_text(Some(&tr("Close dialog")));
    use_button.set_label(&tr("Use this variant"));
    previous_button.set_tooltip_text(Some(&tr("Previous variant")));
    next_button.set_tooltip_text(Some(&tr("Next variant")));
    copy_button.set_tooltip_text(Some(&tr("Copy image")));
    reset_button.set_tooltip_text(Some(&tr("Reset zoom (1)")));
    zoom_out_button.set_tooltip_text(Some(&tr("Zoom out")));
    zoom_in_button.set_tooltip_text(Some(&tr("Zoom in")));

    let items = Rc::new(items);
    let len = items.len();
    let start_index = start_index.min(len.saturating_sub(1));
    // One shared loading spinner over the carousel instead of a spinner per
    // page: during slides and fast flipping the per-page spinners could both
    // be visible for a frame, and showing one overlay keeps the loading state
    // unambiguous.
    let loading_spinner = adw::Spinner::new();
    loading_spinner.set_halign(gtk::Align::Center);
    loading_spinner.set_valign(gtk::Align::Center);
    loading_spinner.set_width_request(32);
    loading_spinner.set_height_request(32);
    loading_spinner.set_can_target(false);
    loading_spinner.set_visible(false);
    preview_overlay.add_overlay(&loading_spinner);
    let mut pages: Vec<ViewerPage> = Vec::with_capacity(len);
    for item in items.iter() {
        let zoom = ZoomView::new();
        let overlay = gtk::Overlay::new();
        overlay.set_hexpand(true);
        overlay.set_vexpand(true);
        overlay.set_child(Some(&zoom));
        carousel.append(&overlay);
        pages.push(ViewerPage {
            overlay,
            zoom,
            url: item.url.clone(),
            loaded: Rc::new(Cell::new(false)),
            loading: Rc::new(Cell::new(false)),
            show_spinner: Rc::new(Cell::new(false)),
            attempts: Rc::new(Cell::new(0)),
        });
    }
    let pages = Rc::new(pages);
    let current = Rc::new(Cell::new(start_index));
    // Adw.Carousel starts at page 0 and reports position 0 before the initial
    // scroll_to lands. Ignore those early reports so opening the preview on
    // a non-first variant does not flash focus back to the first tile.
    let start_synced = Rc::new(Cell::new(start_index == 0));
    let sync_spinner: Rc<dyn Fn()> = {
        let pages = pages.clone();
        let current = current.clone();
        let loading_spinner = loading_spinner.clone();
        Rc::new(move || {
            let visible = pages
                .get(current.get())
                .map(|page| !page.loaded.get() && page.show_spinner.get())
                .unwrap_or(false);
            loading_spinner.set_visible(visible);
        })
    };
    let update_caption: Rc<dyn Fn(usize)> = {
        let items = items.clone();
        let caption_revealer = caption_revealer.clone();
        let caption_label = caption_label.clone();
        Rc::new(move |index: usize| {
            let Some(item) = items.get(index) else {
                caption_label.set_text("");
                caption_revealer.set_reveal_child(false);
                return;
            };
            let text = caption_text(item, index, items.len());
            caption_label.set_text(&text);
            caption_revealer.set_reveal_child(!text.is_empty());
        })
    };

    // A page counts as loaded only once its texture actually arrived. A
    // failed fetch (a throttled or hiccuping CDN response is the usual
    // cause after flipping quickly) leaves the page unloaded: it retries a
    // few times while it stays current, and gets a fresh budget the next
    // time it becomes current, instead of staying blank for the whole
    // session. The spinner only runs on the current page.
    let load_page_cell: Rc<RefCell<Option<LoadPageFn>>> = Rc::new(RefCell::new(None));
    let load_page_weak = Rc::downgrade(&load_page_cell);
    let load_page: LoadPageFn = {
        let pages = pages.clone();
        let current = current.clone();
        let sync_spinner = sync_spinner.clone();
        Rc::new(move |index: usize| {
            let Some(page) = pages.get(index) else {
                return;
            };
            let is_current = current.get() == index;
            if page.loaded.get() {
                if is_current {
                    page.show_spinner.set(false);
                    sync_spinner();
                }
                return;
            }
            if is_current {
                page.show_spinner.set(true);
                sync_spinner();
            }
            if page.loading.replace(true) {
                return;
            }
            let attempt = page.attempts.get() + 1;
            page.attempts.set(attempt);
            let zoom_weak = page.zoom.downgrade();
            let loaded_flag = page.loaded.clone();
            let loading_flag = page.loading.clone();
            let show_spinner_flag = page.show_spinner.clone();
            let current_for_done = current.clone();
            let holder_weak = load_page_weak.clone();
            let sync_spinner_for_done = sync_spinner.clone();
            ui_common::load_texture_async(page.url.clone(), move |texture| {
                loading_flag.set(false);
                match texture {
                    Some(texture) => {
                        loaded_flag.set(true);
                        show_spinner_flag.set(false);
                        sync_spinner_for_done();
                        if let Some(zoom) = zoom_weak.upgrade() {
                            zoom.set_texture(Some(&texture));
                        }
                    }
                    None => {
                        let retry = attempt < 3 && current_for_done.get() == index;
                        show_spinner_flag.set(retry);
                        sync_spinner_for_done();
                        if retry {
                            glib::timeout_add_local_once(Duration::from_millis(600), move || {
                                if current_for_done.get() != index {
                                    return;
                                }
                                let load_page = holder_weak
                                    .upgrade()
                                    .and_then(|holder| holder.borrow().clone());
                                if let Some(load_page) = load_page {
                                    load_page(index);
                                }
                            });
                        }
                    }
                }
            });
        })
    };
    *load_page_cell.borrow_mut() = Some(load_page.clone());

    // Apply the current page's zoom state to the shared chrome: while
    // zoomed the carousel stops swiping and the reset button slides in.
    let apply_zoom_ui: Rc<dyn Fn(usize, bool)> = {
        let current = current.clone();
        let carousel_weak = carousel.downgrade();
        let reset_weak = reset_revealer.downgrade();
        let toast_weak = toast.downgrade();
        let multi = len > 1;
        Rc::new(move |index: usize, zoomed: bool| {
            if current.get() != index {
                return;
            }
            if let Some(carousel) = carousel_weak.upgrade() {
                carousel.set_interactive(!zoomed && multi);
                carousel.set_allow_scroll_wheel(!zoomed);
                carousel.set_allow_mouse_drag(!zoomed);
            }
            if let Some(reset) = reset_weak.upgrade() {
                reset.set_reveal_child(zoomed);
            }
            // While zoomed the carousel stops switching variants: the wheel
            // and touchpad scroll pan the picture (or zoom it) instead. Tell
            // the user once per installation how to get scrolling back,
            // whatever pointer or keyboard zoom they use.
            if zoomed
                && !nonsteam_core::config::exists_in_config("preview-zoom-tip")
                && let Some(toast_overlay) = toast_weak.upgrade()
            {
                let _ = nonsteam_core::config::write_config("preview-zoom-tip", "1\n");
                let text = if multi {
                    tr("Press 1 to reset the zoom and scroll to other images again.")
                } else {
                    tr("Press 1 to reset the zoom.")
                };
                let message = adw::Toast::new(&text);
                message.set_timeout(6);
                toast_overlay.add_toast(message);
            }
        })
    };
    for (index, page) in pages.iter().enumerate() {
        let apply_ui = apply_zoom_ui.clone();
        let zoom_weak = page.zoom.downgrade();
        page.zoom.set_on_changed(move |_| {
            if let Some(zoom) = zoom_weak.upgrade() {
                apply_ui(index, zoom.is_transformed());
            }
        });
    }

    if len > 0 {
        update_caption(start_index);
        load_page(start_index);
        if start_index + 1 < len {
            load_page(start_index + 1);
        }
        if start_index > 0 {
            load_page(start_index - 1);
        }
    }
    if len > 0 {
        // Adw.Carousel always starts at page 0. Delay the initial scroll_to
        // and the picker sync until the preview dialog is actually mapped
        // and visible; no scroll happens while the dialog is still hidden.
        let start_page = pages[start_index].overlay.clone();
        let carousel_for_map = carousel.clone();
        let on_view_change_for_map = on_view_change.clone();
        dialog.connect_map(move |_| {
            on_view_change_for_map(start_index);
            carousel_for_map.scroll_to(&start_page, false);
            let start_page = start_page.clone();
            let carousel_for_tick = carousel_for_map.clone();
            carousel_for_tick.add_tick_callback(move |widget, _| {
                if widget.width() == 0 {
                    return glib::ControlFlow::Continue;
                }
                widget.scroll_to(&start_page, false);
                glib::ControlFlow::Break
            });
        });
    }
    navigation_controls.set_visible(len > 1);
    carousel.set_allow_long_swipes(false);
    carousel.set_interactive(len > 1);
    carousel.set_allow_scroll_wheel(true);
    carousel.set_allow_mouse_drag(true);

    let step: Rc<dyn Fn(i32)> = {
        let carousel = carousel.clone();
        let pages = pages.clone();
        let current = current.clone();
        Rc::new(move |delta: i32| {
            if len == 0 {
                return;
            }
            let len_i = len as i32;
            let index = ((current.get() as i32 + delta) % len_i + len_i) % len_i;
            if let Some(page) = pages.get(index as usize) {
                carousel.scroll_to(&page.overlay, true);
            }
        })
    };

    previous_button.connect_clicked({
        let step = step.clone();
        move |_| step(-1)
    });
    next_button.connect_clicked({
        let step = step.clone();
        move |_| step(1)
    });

    // Carousel page changes: reset the outgoing page's zoom, update the
    // caption and load the new page and its neighbours.
    {
        let pages = pages.clone();
        let current = current.clone();
        let update_caption = update_caption.clone();
        let apply_zoom_ui = apply_zoom_ui.clone();
        let load_page = load_page.clone();
        let on_view_change = on_view_change.clone();
        let sync_spinner = sync_spinner.clone();
        let start_synced = start_synced.clone();
        carousel.connect_position_notify(move |carousel| {
            if len == 0 {
                return;
            }
            let raw = carousel.position().round();
            if raw < 0.0 {
                return;
            }
            let new_index = (raw as usize).min(len - 1);
            if !start_synced.get() {
                if new_index == start_index {
                    start_synced.set(true);
                } else {
                    return;
                }
            }
            let old = current.get();
            if new_index == old {
                return;
            }
            if let Some(old_page) = pages.get(old) {
                old_page.zoom.reset_now();
                old_page.show_spinner.set(false);
            }
            current.set(new_index);
            on_view_change(new_index);
            if let Some(new_page) = pages.get(new_index)
                && !new_page.loaded.get()
            {
                // A fresh visit gets a fresh retry budget for a page whose
                // earlier loads failed.
                new_page.attempts.set(0);
            }
            update_caption(new_index);
            if let Some(page) = pages.get(new_index) {
                apply_zoom_ui(new_index, page.zoom.is_transformed());
            }
            sync_spinner();
            load_page(new_index);
            if new_index + 1 < len {
                load_page(new_index + 1);
            }
            if new_index > 0 {
                load_page(new_index - 1);
            }
        });
    }

    let copy_current: Rc<dyn Fn()> = {
        let pages = pages.clone();
        let current = current.clone();
        let toast_weak = toast.downgrade();
        Rc::new(move || {
            let Some(page) = pages.get(current.get()) else {
                return;
            };
            let Some(texture) = page.zoom.texture() else {
                return;
            };
            if let Some(display) = gtk::gdk::Display::default() {
                display.clipboard().set_texture(&texture);
                if let Some(toast) = toast_weak.upgrade() {
                    let message = adw::Toast::new(&tr("Copied to clipboard"));
                    message.set_timeout(1);
                    toast.add_toast(message);
                }
            }
        })
    };
    copy_button.connect_clicked({
        let copy_current = copy_current.clone();
        move |_| copy_current()
    });

    zoom_in_button.connect_clicked({
        let pages = pages.clone();
        let current = current.clone();
        move |_| {
            if let Some(page) = pages.get(current.get()) {
                page.zoom.zoom_in();
            }
        }
    });
    zoom_out_button.connect_clicked({
        let pages = pages.clone();
        let current = current.clone();
        move |_| {
            if let Some(page) = pages.get(current.get()) {
                page.zoom.zoom_out();
            }
        }
    });
    reset_button.connect_clicked({
        let pages = pages.clone();
        let current = current.clone();
        move |_| {
            if let Some(page) = pages.get(current.get()) {
                page.zoom.reset();
            }
        }
    });

    back_button.connect_clicked({
        let dialog_weak = dialog.downgrade();
        move |_| {
            if let Some(dialog) = dialog_weak.upgrade() {
                dialog.close();
            }
        }
    });
    use_button.connect_clicked({
        let items = items.clone();
        let current = current.clone();
        let dialog_weak = dialog.downgrade();
        move |_| {
            let url = items
                .get(current.get())
                .map(|item| item.url.clone())
                .unwrap_or_default();
            if url.is_empty() {
                return;
            }
            on_use(url);
            if let Some(dialog) = dialog_weak.upgrade() {
                dialog.close();
            }
        }
    });

    if let Some(root) = dialog.child() {
        // Keyboard shortcuts, following Bazaar's screenshot page: arrows
        // switch variants, Ctrl + plus / minus / 0 zoom and reset, Ctrl+C
        // copies the image.
        let zero_codes: Vec<u32> = gtk::gdk::Display::default()
            .and_then(|display| display.map_keyval(gtk::gdk::Key::_0))
            .unwrap_or_default()
            .iter()
            .map(|key| key.keycode())
            .collect();
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let step = step.clone();
            let pages = pages.clone();
            let current = current.clone();
            let copy_current = copy_current.clone();
            keys.connect_key_pressed(move |_, key, code, state| {
                let ctrl = state.contains(gtk::gdk::ModifierType::CONTROL_MASK)
                    || state.contains(gtk::gdk::ModifierType::META_MASK);
                if ctrl {
                    match key {
                        gtk::gdk::Key::plus | gtk::gdk::Key::equal | gtk::gdk::Key::KP_Add => {
                            if let Some(page) = pages.get(current.get()) {
                                page.zoom.zoom_in();
                            }
                            glib::Propagation::Stop
                        }
                        gtk::gdk::Key::minus
                        | gtk::gdk::Key::underscore
                        | gtk::gdk::Key::KP_Subtract => {
                            if let Some(page) = pages.get(current.get()) {
                                page.zoom.zoom_out();
                            }
                            glib::Propagation::Stop
                        }
                        gtk::gdk::Key::KP_0 => {
                            if let Some(page) = pages.get(current.get()) {
                                page.zoom.reset();
                            }
                            glib::Propagation::Stop
                        }
                        _ if key == gtk::gdk::Key::_0 || zero_codes.contains(&code) => {
                            // On the Slovak layout the 0 key needs Shift for
                            // its digit level; matching its keycode keeps
                            // Ctrl+0 working by physical key as well.
                            if let Some(page) = pages.get(current.get()) {
                                page.zoom.reset();
                            }
                            glib::Propagation::Stop
                        }
                        gtk::gdk::Key::c | gtk::gdk::Key::C => {
                            copy_current();
                            glib::Propagation::Stop
                        }
                        _ => glib::Propagation::Proceed,
                    }
                } else {
                    match key {
                        gtk::gdk::Key::Left => {
                            step(-1);
                            glib::Propagation::Stop
                        }
                        gtk::gdk::Key::Right => {
                            step(1);
                            glib::Propagation::Stop
                        }
                        gtk::gdk::Key::_1
                        | gtk::gdk::Key::exclam
                        | gtk::gdk::Key::plus
                        | gtk::gdk::Key::KP_1 => {
                            if let Some(page) = pages.get(current.get()) {
                                page.zoom.reset();
                            }
                            glib::Propagation::Stop
                        }
                        _ => glib::Propagation::Proceed,
                    }
                }
            });
        }
        root.add_controller(keys);

        // A downward touch swipe dismisses the viewer when the image is not
        // zoomed, the same gesture Bazaar's screenshot page accepts.
        let swipe = gtk::GestureSwipe::new();
        swipe.set_touch_only(true);
        swipe.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let pages = pages.clone();
            let current = current.clone();
            let dialog_weak = dialog.downgrade();
            swipe.connect_swipe(move |_, _vx, vy| {
                let zoomed = pages
                    .get(current.get())
                    .map(|page| page.zoom.is_transformed())
                    .unwrap_or(false);
                if !zoomed
                    && vy > 500.0
                    && let Some(dialog) = dialog_weak.upgrade()
                {
                    dialog.close();
                }
            });
        }
        root.add_controller(swipe);

        // Touchpad two-finger scroll down dismisses the viewer unless the
        // image is zoomed (then the zoom widget consumes the scroll for
        // panning).
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let pages = pages.clone();
            let current = current.clone();
            let dialog_weak = dialog.downgrade();
            let accumulated = Rc::new(Cell::new(0.0f64));
            scroll.connect_scroll(move |controller, dx, dy| {
                let Some(device) = controller.current_event_device() else {
                    return glib::Propagation::Proceed;
                };
                if device.source() != gtk::gdk::InputSource::Touchpad {
                    return glib::Propagation::Proceed;
                }
                let zoomed = pages
                    .get(current.get())
                    .map(|page| page.zoom.is_transformed())
                    .unwrap_or(false);
                if zoomed {
                    return glib::Propagation::Proceed;
                }
                if dx.abs() >= dy.abs() {
                    return glib::Propagation::Proceed;
                }
                accumulated.set(accumulated.get() + dy);
                if accumulated.get() > 260.0
                    && let Some(dialog) = dialog_weak.upgrade()
                {
                    dialog.close();
                    return glib::Propagation::Stop;
                }
                if accumulated.get() < -40.0 {
                    accumulated.set(0.0);
                }
                glib::Propagation::Proceed
            });
        }
        root.add_controller(scroll);

        // Keep Enter using the variant, as before.
        let use_for_return = use_button.clone();
        crate::flow_keys::install_return_action(
            &root,
            Rc::new(move || {
                if use_for_return.is_sensitive() {
                    use_for_return.emit_clicked();
                }
            }),
        );
    }

    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TEST_DIALOG_METRICS").is_some() {
        println!(
            "PREVIEW-VIEWER presenting w={} h={} pages={}",
            dialog.content_width(),
            dialog.content_height(),
            len
        );
    }
    crate::present_dialog("artwork-preview", &dialog, parent);
    let use_for_focus = use_button.clone();
    crate::flow_keys::focus_when_ready(use_for_focus.upcast(), "preview use");
    dialog
}
