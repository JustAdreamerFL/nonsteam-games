use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};

mod imp {
    use super::*;

    type ZoomCallback = Box<dyn Fn(f64)>;

    pub struct ZoomView {
        pub texture: RefCell<Option<gdk::Texture>>,
        pub zoom: Cell<f64>,
        pub pan_x: Cell<f64>,
        pub pan_y: Cell<f64>,
        pub mouse_x: Cell<f64>,
        pub mouse_y: Cell<f64>,
        pub gesture_start_zoom: Cell<f64>,
        pub drag_start_x: Cell<f64>,
        pub drag_start_y: Cell<f64>,
        pub dragging: Cell<bool>,
        pub animation: RefCell<Option<adw::TimedAnimation>>,
        pub on_changed: RefCell<Option<ZoomCallback>>,
    }

    impl Default for ZoomView {
        fn default() -> Self {
            Self {
                texture: RefCell::new(None),
                zoom: Cell::new(1.0),
                pan_x: Cell::new(0.0),
                pan_y: Cell::new(0.0),
                mouse_x: Cell::new(0.0),
                mouse_y: Cell::new(0.0),
                gesture_start_zoom: Cell::new(1.0),
                drag_start_x: Cell::new(0.0),
                drag_start_y: Cell::new(0.0),
                dragging: Cell::new(false),
                animation: RefCell::new(None),
                on_changed: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ZoomView {
        const NAME: &'static str = "NsgZoomView";
        type Type = super::ZoomView;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for ZoomView {}

    impl WidgetImpl for ZoomView {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (0, 320, -1, -1),
                gtk::Orientation::Vertical => (0, 200, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(texture) = self.texture.borrow().clone() else {
                return;
            };
            let widget = self.obj();
            let width = widget.width() as f64;
            let height = widget.height() as f64;
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            let texture_width = texture.width() as f64;
            let texture_height = texture.height() as f64;
            if texture_width <= 0.0 || texture_height <= 0.0 {
                return;
            }
            // Same 25 px breathing room the Bazaar screenshot viewer leaves
            // around an image, so a full-bleed logo never touches the OSD
            // overlay boxes at the bottom.
            let margin = 25.0;
            let available_width = (width - margin * 2.0).max(1.0);
            let available_height = (height - margin * 2.0).max(1.0);
            let aspect = texture_width / texture_height;
            let mut fit_width = available_width;
            let mut fit_height = fit_width / aspect;
            if fit_height > available_height {
                fit_height = available_height;
                fit_width = fit_height * aspect;
            }
            let fit_x = (width - fit_width) / 2.0;
            let fit_y = (height - fit_height) / 2.0;

            let zoom = self.zoom.get();
            let pan_x = self.pan_x.get();
            let pan_y = self.pan_y.get();

            snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32));
            snapshot.save();
            // Screen = centre + pan + (point - centre) * zoom, the same
            // transform Bazaar's zoom widget applies to its child widget.
            snapshot.translate(&graphene::Point::new(
                (width / 2.0 + pan_x) as f32,
                (height / 2.0 + pan_y) as f32,
            ));
            snapshot.scale(zoom as f32, zoom as f32);
            snapshot.translate(&graphene::Point::new(
                (-width / 2.0) as f32,
                (-height / 2.0) as f32,
            ));
            let rect = graphene::Rect::new(
                fit_x as f32,
                fit_y as f32,
                fit_width as f32,
                fit_height as f32,
            );
            // Bazaar switches to nearest filtering past 4.5x so individual
            // pixels stay crisp instead of turning into mush.
            let filter = if zoom > 4.5 {
                gtk::gsk::ScalingFilter::Nearest
            } else {
                gtk::gsk::ScalingFilter::Trilinear
            };
            snapshot.append_scaled_texture(&texture, filter, &rect);
            snapshot.restore();
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct ZoomView(ObjectSubclass<imp::ZoomView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

const MIN_ZOOM: f64 = 1.0;
const MAX_ZOOM: f64 = 5.0;
const ZOOM_STEP: f64 = 1.2;
const ZOOM_ANIMATION_MS: u32 = 150;

impl ZoomView {
    pub fn new() -> Self {
        let widget: Self = glib::Object::builder().build();
        widget.set_focusable(true);
        widget.set_hexpand(true);
        widget.set_vexpand(true);
        widget.set_overflow(gtk::Overflow::Hidden);

        let motion = gtk::EventControllerMotion::new();
        {
            let weak = widget.downgrade();
            motion.connect_motion(move |_, x, y| {
                if let Some(widget) = weak.upgrade() {
                    let imp = widget.imp();
                    imp.mouse_x.set(x);
                    imp.mouse_y.set(y);
                }
            });
        }
        widget.add_controller(motion);

        let zoom_gesture = gtk::GestureZoom::new();
        {
            let weak = widget.downgrade();
            zoom_gesture.connect_begin(move |_, _| {
                if let Some(widget) = weak.upgrade() {
                    let zoom = widget.imp().zoom.get();
                    widget.imp().gesture_start_zoom.set(zoom);
                }
            });
        }
        {
            let weak = widget.downgrade();
            zoom_gesture.connect_scale_changed(move |gesture, scale| {
                let Some(widget) = weak.upgrade() else {
                    return;
                };
                let current = widget.imp().zoom.get();
                let target = widget.imp().gesture_start_zoom.get() * scale;
                if current > 0.0 {
                    let factor = target / current;
                    if let Some((cx, cy)) = gesture.bounding_box_center() {
                        widget.zoom_at_point(factor, cx, cy);
                    }
                }
            });
        }
        widget.add_controller(zoom_gesture);

        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        {
            let weak = widget.downgrade();
            drag.connect_drag_begin(move |gesture, _, _| {
                let Some(widget) = weak.upgrade() else {
                    return;
                };
                let imp = widget.imp();
                if !widget.is_transformed() {
                    // Not zoomed: let the carousel (or a swipe-to-close
                    // handler above us) own the drag instead.
                    gesture.set_state(gtk::EventSequenceState::Denied);
                    return;
                }
                imp.drag_start_x.set(imp.pan_x.get());
                imp.drag_start_y.set(imp.pan_y.get());
                imp.dragging.set(true);
            });
        }
        {
            let weak = widget.downgrade();
            drag.connect_drag_update(move |_, offset_x, offset_y| {
                let Some(widget) = weak.upgrade() else {
                    return;
                };
                let imp = widget.imp();
                if !imp.dragging.get() {
                    return;
                }
                imp.pan_x.set(imp.drag_start_x.get() + offset_x);
                imp.pan_y.set(imp.drag_start_y.get() + offset_y);
                widget.constrain_pan();
                widget.queue_draw();
            });
        }
        {
            let weak = widget.downgrade();
            drag.connect_drag_end(move |_, _, _| {
                if let Some(widget) = weak.upgrade() {
                    widget.imp().dragging.set(false);
                }
            });
        }
        widget.add_controller(drag);

        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::KINETIC,
        );
        {
            let weak = widget.downgrade();
            scroll.connect_scroll(move |controller, dx, dy| {
                let Some(widget) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let Some(device) = controller.current_event_device() else {
                    return glib::Propagation::Proceed;
                };
                match device.source() {
                    gdk::InputSource::Mouse => {
                        // Mouse wheel zooms around the pointer, like Bazaar's
                        // screenshot viewer. Pure horizontal wheel events are
                        // left alone for the carousel.
                        if dy == 0.0 || dx.abs() >= dy.abs() {
                            return glib::Propagation::Proceed;
                        }
                        let factor = if dy < 0.0 { 1.1 } else { 0.9 };
                        let imp = widget.imp();
                        let (x, y) = (imp.mouse_x.get(), imp.mouse_y.get());
                        widget.zoom_at_point(factor, x, y);
                        glib::Propagation::Stop
                    }
                    gdk::InputSource::Touchpad => {
                        if !widget.is_transformed() {
                            // Unzoomed: the page handles the touchpad scroll
                            // (page switching / swipe to close).
                            return glib::Propagation::Proceed;
                        }
                        // Zoomed: two-finger scrolling pans the image.
                        let imp = widget.imp();
                        imp.pan_x.set(imp.pan_x.get() - dx);
                        imp.pan_y.set(imp.pan_y.get() - dy);
                        widget.constrain_pan();
                        widget.queue_draw();
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
        }
        widget.add_controller(scroll);
        widget
    }

    pub fn set_texture(&self, texture: Option<&gdk::Texture>) {
        self.imp().texture.replace(texture.cloned());
        self.constrain_pan();
        self.queue_draw();
    }

    pub fn has_texture(&self) -> bool {
        self.imp().texture.borrow().is_some()
    }

    pub fn texture(&self) -> Option<gdk::Texture> {
        self.imp().texture.borrow().clone()
    }

    pub fn set_on_changed<F: Fn(f64) + 'static>(&self, callback: F) {
        self.imp().on_changed.replace(Some(Box::new(callback)));
    }

    fn notify_changed(&self) {
        let zoom = self.imp().zoom.get();
        let callback = self.imp().on_changed.borrow();
        if let Some(callback) = callback.as_ref() {
            callback(zoom);
        }
    }

    pub fn zoom_level(&self) -> f64 {
        self.imp().zoom.get()
    }

    pub fn is_transformed(&self) -> bool {
        let imp = self.imp();
        (imp.zoom.get() - 1.0).abs() >= 0.001
            || imp.pan_x.get().abs() >= 0.5
            || imp.pan_y.get().abs() >= 0.5
    }

    fn constrain_pan(&self) {
        let width = self.width() as f64;
        let height = self.height() as f64;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let imp = self.imp();
        let zoom = imp.zoom.get();
        let overpan_x = width * 0.5;
        let overpan_y = height * 0.5;
        let range_x = ((width * zoom - width) / 2.0).max(0.0);
        let range_y = ((height * zoom - height) / 2.0).max(0.0);
        let max_pan_x = range_x + overpan_x;
        let max_pan_y = range_y + overpan_y;
        imp.pan_x.set(imp.pan_x.get().clamp(-max_pan_x, max_pan_x));
        imp.pan_y.set(imp.pan_y.get().clamp(-max_pan_y, max_pan_y));
    }

    /// Zoom by `factor`, keeping the content point under (`center_x`,
    /// `center_y`) in place. Mirrors Bazaar's `bz_zoom_zoom_at_point`.
    fn zoom_at_point(&self, factor: f64, center_x: f64, center_y: f64) {
        let widget_width = self.width() as f64;
        let widget_height = self.height() as f64;
        if widget_width <= 0.0 || widget_height <= 0.0 {
            return;
        }
        let imp = self.imp();
        let old_zoom = imp.zoom.get();
        let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (new_zoom - old_zoom).abs() < 0.001 {
            return;
        }
        let widget_center_x = widget_width / 2.0;
        let widget_center_y = widget_height / 2.0;
        let old_content_x = center_x - widget_center_x - imp.pan_x.get();
        let old_content_y = center_y - widget_center_y - imp.pan_y.get();
        let zoom_ratio = new_zoom / old_zoom;
        let new_content_x = old_content_x * zoom_ratio;
        let new_content_y = old_content_y * zoom_ratio;
        imp.zoom.set(new_zoom);
        imp.pan_x.set(center_x - widget_center_x - new_content_x);
        imp.pan_y.set(center_y - widget_center_y - new_content_y);
        self.constrain_pan();
        self.queue_draw();
        self.notify_changed();
    }

    fn animate_to(&self, target_zoom: f64, target_pan_x: f64, target_pan_y: f64) {
        let imp = self.imp();
        if let Some(old) = imp.animation.borrow_mut().take() {
            old.pause();
        }
        let start_zoom = imp.zoom.get();
        let start_pan_x = imp.pan_x.get();
        let start_pan_y = imp.pan_y.get();
        let target_zoom = target_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let weak = self.downgrade();
        let target = adw::CallbackAnimationTarget::new(move |value| {
            let Some(widget) = weak.upgrade() else {
                return;
            };
            let imp = widget.imp();
            imp.zoom
                .set(start_zoom + (target_zoom - start_zoom) * value);
            imp.pan_x
                .set(start_pan_x + (target_pan_x - start_pan_x) * value);
            imp.pan_y
                .set(start_pan_y + (target_pan_y - start_pan_y) * value);
            widget.constrain_pan();
            widget.queue_draw();
            widget.notify_changed();
        });
        let animation = adw::TimedAnimation::new(self, 0.0, 1.0, ZOOM_ANIMATION_MS, target);
        animation.set_easing(adw::Easing::EaseOutCubic);
        animation.play();
        imp.animation.replace(Some(animation));
    }

    pub fn zoom_in(&self) {
        let width = self.width() as f64;
        let height = self.height() as f64;
        let center_x = width / 2.0;
        let center_y = height / 2.0;
        let imp = self.imp();
        let old_zoom = imp.zoom.get();
        let new_zoom = (old_zoom * ZOOM_STEP).clamp(MIN_ZOOM, MAX_ZOOM);
        if (new_zoom - old_zoom).abs() < 0.001 {
            return;
        }
        let widget_center_x = width / 2.0;
        let widget_center_y = height / 2.0;
        let old_content_x = center_x - widget_center_x - imp.pan_x.get();
        let old_content_y = center_y - widget_center_y - imp.pan_y.get();
        let zoom_ratio = new_zoom / old_zoom;
        let new_content_x = old_content_x * zoom_ratio;
        let new_content_y = old_content_y * zoom_ratio;
        let new_pan_x = center_x - widget_center_x - new_content_x;
        let new_pan_y = center_y - widget_center_y - new_content_y;
        self.animate_to(new_zoom, new_pan_x, new_pan_y);
    }

    pub fn zoom_out(&self) {
        let width = self.width() as f64;
        let height = self.height() as f64;
        let center_x = width / 2.0;
        let center_y = height / 2.0;
        let imp = self.imp();
        let old_zoom = imp.zoom.get();
        let new_zoom = (old_zoom / ZOOM_STEP).clamp(MIN_ZOOM, MAX_ZOOM);
        if (new_zoom - old_zoom).abs() < 0.001 {
            return;
        }
        let widget_center_x = width / 2.0;
        let widget_center_y = height / 2.0;
        let old_content_x = center_x - widget_center_x - imp.pan_x.get();
        let old_content_y = center_y - widget_center_y - imp.pan_y.get();
        let zoom_ratio = new_zoom / old_zoom;
        let new_content_x = old_content_x * zoom_ratio;
        let new_content_y = old_content_y * zoom_ratio;
        let new_pan_x = center_x - widget_center_x - new_content_x;
        let new_pan_y = center_y - widget_center_y - new_content_y;
        self.animate_to(new_zoom, new_pan_x, new_pan_y);
    }

    pub fn reset(&self) {
        self.animate_to(1.0, 0.0, 0.0);
    }

    /// Put the view back at the fitted, unzoomed state without animation.
    pub fn reset_now(&self) {
        let imp = self.imp();
        if let Some(old) = imp.animation.borrow_mut().take() {
            old.pause();
        }
        imp.zoom.set(1.0);
        imp.pan_x.set(0.0);
        imp.pan_y.set(0.0);
        self.queue_draw();
        self.notify_changed();
    }
}
