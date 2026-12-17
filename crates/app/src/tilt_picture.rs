use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::{Cell, RefCell};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TiltPicture {
        pub texture: RefCell<Option<gdk::Texture>>,
        pub tilt_x: Cell<f32>,
        pub tilt_y: Cell<f32>,
        pub scale: Cell<f32>,
        pub min_width: Cell<i32>,
        pub min_height: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TiltPicture {
        const NAME: &'static str = "NsgTiltPicture";
        type Type = super::TiltPicture;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for TiltPicture {}

    impl WidgetImpl for TiltPicture {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let min_width = self.min_width.get();
            let min_height = self.min_height.get();
            match orientation {
                gtk::Orientation::Horizontal => (min_width, min_width, -1, -1),
                gtk::Orientation::Vertical => (min_height, min_height, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(texture) = self.texture.borrow().clone() else {
                return;
            };
            let width = self.obj().width().max(1) as f32;
            let height = self.obj().height().max(1) as f32;
            #[cfg(not(windows))]
            let tilt_x = self.tilt_x.get();
            #[cfg(not(windows))]
            let tilt_y = self.tilt_y.get();
            #[cfg(not(windows))]
            let scale = self.scale.get().max(0.1);

            // The Windows GSK renderer draws the texture as a flat magenta
            // block once a 3D transform (perspective/translate_3d) is on the
            // snapshot. Keep the cover fit but use 2D transforms there; the
            // hover tilt is a Linux/macOS effect.
            #[cfg(windows)]
            {
                let _ = (self.tilt_x.get(), self.tilt_y.get(), self.scale.get());
                let bounds =
                    gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, 0.0, width, height), 12.0);
                snapshot.push_rounded_clip(&bounds);
                let texture_width = texture.width() as f32;
                let texture_height = texture.height() as f32;
                if texture_width > 0.0 && texture_height > 0.0 {
                    let cover = (width / texture_width).max(height / texture_height);
                    let draw_width = texture_width * cover;
                    let draw_height = texture_height * cover;
                    let offset_x = (width - draw_width) / 2.0;
                    let offset_y = (height - draw_height) / 2.0;
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(offset_x, offset_y));
                    snapshot.scale(cover, cover);
                    snapshot.append_texture(
                        &texture,
                        &graphene::Rect::new(0.0, 0.0, texture_width, texture_height),
                    );
                    snapshot.restore();
                }
                snapshot.pop();
            }

            #[cfg(not(windows))]
            {
                // Clip to the widget bounds before applying the 3D tilt, otherwise
                // the tilted, enlarged texture spills over neighbouring cards and
                // over the caption.
                let bounds =
                    gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, 0.0, width, height), 12.0);
                snapshot.push_rounded_clip(&bounds);
                snapshot.save();
                snapshot.translate_3d(&graphene::Point3D::new(width / 2.0, height / 2.0, 0.0));
                snapshot.perspective(800.0);
                if tilt_x.abs() > f32::EPSILON {
                    snapshot.rotate_3d(tilt_x, &graphene::Vec3::new(1.0, 0.0, 0.0));
                }
                if tilt_y.abs() > f32::EPSILON {
                    snapshot.rotate_3d(tilt_y, &graphene::Vec3::new(0.0, 1.0, 0.0));
                }
                snapshot.scale_3d(scale, scale, 1.0);
                snapshot.translate_3d(&graphene::Point3D::new(-width / 2.0, -height / 2.0, 0.0));
                let rect = graphene::Rect::new(0.0, 0.0, width, height);
                let clip = gsk::RoundedRect::from_rect(rect, 12.0);
                snapshot.push_rounded_clip(&clip);
                let texture_width = texture.width() as f32;
                let texture_height = texture.height() as f32;
                if texture_width > 0.0 && texture_height > 0.0 {
                    let cover = (width / texture_width).max(height / texture_height);
                    let draw_width = texture_width * cover;
                    let draw_height = texture_height * cover;
                    let offset_x = (width - draw_width) / 2.0;
                    let offset_y = (height - draw_height) / 2.0;
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(offset_x, offset_y));
                    snapshot.scale(cover, cover);
                    snapshot.append_texture(
                        &texture,
                        &graphene::Rect::new(0.0, 0.0, texture_width, texture_height),
                    );
                    snapshot.restore();
                }
                snapshot.pop();
                snapshot.restore();
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    pub struct TiltPicture(ObjectSubclass<imp::TiltPicture>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl TiltPicture {
    pub fn new() -> Self {
        let widget: Self = glib::Object::builder().build();
        widget.set_tilt_scale(1.0);
        widget.imp().min_width.set(220);
        widget.imp().min_height.set(330);
        widget
    }

    /// Minimum size the widget asks its parent for; the default is the 220x330
    /// library card, while the Edit sheet banner measures as a wide strip.
    pub fn set_min_size(&self, width: i32, height: i32) {
        if self.imp().min_width.get() == width && self.imp().min_height.get() == height {
            return;
        }
        self.imp().min_width.set(width);
        self.imp().min_height.set(height);
        self.queue_resize();
    }

    pub fn set_texture(&self, texture: Option<&gdk::Texture>) {
        self.imp().texture.replace(texture.cloned());
        self.queue_draw();
    }

    pub fn set_tilt(&self, tilt_x: f32, tilt_y: f32) {
        self.imp().tilt_x.set(tilt_x);
        self.imp().tilt_y.set(tilt_y);
        self.queue_draw();
    }

    pub fn set_tilt_scale(&self, scale: f32) {
        self.imp().scale.set(scale);
        self.queue_draw();
    }
}
