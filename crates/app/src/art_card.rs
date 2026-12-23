//! One artwork card used everywhere the app shows a game: the library grid,
//! the Add Game match preview and the Edit sheet banner. The card is one
//! button, so a click anywhere on it runs the same action; on hover the veil
//! and the bold caption fade in to advertise that the artwork can be changed.

use gtk::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::i18n::tr;
use crate::tilt_picture::TiltPicture;
use crate::ui_builder;
use crate::ui_common;

#[derive(Clone)]
pub struct ArtCard {
    button: gtk::Button,
    art_slot: gtk::Box,
    hover_layer: gtk::Overlay,
    caption: gtk::Box,
    caption_label: gtk::Label,
    // Every ArtCard clone is a handle on the same GTK widgets, so this
    // state has to be shared too: separate RefCells per clone left clones
    // holding stale widgets and every update appended another picture next
    // to the old one instead of replacing it.
    art_min: Rc<RefCell<(i32, i32)>>,
    current_art: Rc<RefCell<Option<gtk::Widget>>>,
    caption_pinned: Rc<Cell<bool>>,
}

impl ArtCard {
    /// Build the shared card shell from `card.blp`. The caller sizes it with
    /// `set_portrait_size` (library card shape) or `set_banner_shape` (wide
    /// banner in the Edit sheet).
    pub fn new(caption: Option<&str>, edit_label: &str) -> Self {
        let builder = ui_builder("card");
        let button: gtk::Button = builder.object("card").expect("art card");
        let art_slot: gtk::Box = builder.object("art_slot").expect("card art slot");
        let hover_layer: gtk::Overlay = builder.object("hover_layer").expect("card hover layer");
        let caption_box: gtk::Box = builder.object("caption").expect("card caption");
        let caption_label: gtk::Label =
            builder.object("caption_label").expect("card caption label");
        let hint_label: gtk::Label = builder.object("hint_label").expect("card hint");
        hint_label.set_label(edit_label);
        hover_layer.set_opacity(0.0);
        caption_box.set_opacity(0.0);
        let card = Self {
            button,
            art_slot,
            hover_layer,
            caption: caption_box,
            caption_label,
            art_min: Rc::new(RefCell::new((220, 330))),
            current_art: Rc::new(RefCell::new(None)),
            caption_pinned: Rc::new(Cell::new(false)),
        };
        card.set_caption(caption);
        card.install_hover();
        card
    }

    /// Use the same card shell and hover animation with an externally sized
    /// well, rather than nesting an extra card and margins around the art.
    pub(crate) fn for_artwork_slot(caption: &str, well: &impl IsA<gtk::Widget>) -> Self {
        Self::for_image_well(caption, &tr("Show variants"), "view-grid-symbolic", well)
    }

    pub(crate) fn for_picker(caption: &str, well: &impl IsA<gtk::Widget>) -> Self {
        Self::for_image_well(caption, &tr("Preview"), "view-reveal-symbolic", well)
    }

    pub(crate) fn add_decoration(&self, widget: &impl IsA<gtk::Widget>) {
        self.button
            .child()
            .and_downcast::<gtk::Overlay>()
            .expect("art card overlay")
            .add_overlay(widget);
    }

    fn for_image_well(
        caption: &str,
        hint: &str,
        icon_name: &str,
        well: &impl IsA<gtk::Widget>,
    ) -> Self {
        let card = Self::new(Some(caption), hint);
        card.button.set_size_request(-1, -1);
        card.button.set_halign(gtk::Align::Fill);
        card.button.set_valign(gtk::Align::Fill);
        card.caption_label.set_max_width_chars(1);
        card.caption_label.set_hexpand(true);
        if let Some(icon) = card
            .hover_layer
            .last_child()
            .and_then(|hint| hint.first_child())
            .and_downcast::<gtk::Image>()
        {
            icon.set_icon_name(Some(icon_name));
        }
        card.art_slot.append(well);
        card.pin_caption();
        card.button.set_tooltip_text(Some(caption));
        card
    }

    /// The 2:3 library card.
    pub fn portraited(caption: &str, edit_label: &str) -> Self {
        let card = Self::new(Some(caption), edit_label);
        card.set_portrait_size(220, 330);
        card
    }

    /// The wide banner in the Edit sheet: fills the row width, keeps a fixed
    /// height, and carries no caption text (so no caption gradient either).
    pub fn banner(height: i32, edit_label: &str) -> Self {
        let card = Self::new(None, edit_label);
        card.set_banner_shape(height);
        card
    }

    pub fn button(&self) -> gtk::Button {
        self.button.clone()
    }

    pub fn set_portrait_size(&self, width: i32, height: i32) {
        self.button.set_size_request(width, height);
        self.button.set_halign(gtk::Align::Center);
        self.art_min.replace((width, height));
        self.refresh_current_art();
    }

    pub fn set_banner_shape(&self, height: i32) {
        self.button.set_size_request(-1, height);
        self.button.set_halign(gtk::Align::Fill);
        self.button.set_hexpand(true);
        self.art_min.replace((1, height));
        self.refresh_current_art();
    }

    pub fn set_caption(&self, text: Option<&str>) {
        match text {
            Some(text) => {
                self.caption_label.set_label(text);
                self.caption_label.set_tooltip_text(Some(text));
                self.caption.set_visible(true);
                self.caption.set_opacity(0.0);
            }
            None => self.caption.set_visible(false),
        }
    }

    /// Keep the caption visible at rest. Match and picker cards need it to
    /// tell same-named releases apart; the library and edit cards keep the
    /// hover/focus reveal.
    pub fn pin_caption(&self) {
        self.caption_pinned.set(true);
        self.caption.set_opacity(1.0);
    }

    pub fn connect_clicked<F: Fn() + 'static>(&self, callback: F) {
        self.button.connect_clicked(move |_| callback());
    }

    /// Show a texture loaded elsewhere (a URL preview, a live variant pick).
    /// An already displayed TiltPicture just gets the new texture: repeated
    /// updates (live preview, refresh after the editor closes) never stack
    /// several pictures inside the one art slot.
    pub fn show_texture(&self, texture: Option<&gtk::gdk::Texture>) {
        if let Some(texture) = texture {
            if let Some(tilt) = self.current_tilt() {
                tilt.set_texture(Some(texture));
                return;
            }
            let tilt = TiltPicture::new();
            let (min_width, min_height) = *self.art_min.borrow();
            tilt.set_min_size(min_width, min_height);
            tilt.set_hexpand(true);
            tilt.set_vexpand(true);
            tilt.set_texture(Some(texture));
            self.replace_art(tilt.upcast());
        }
    }

    /// Show artwork from an image file, keeping the widget-level texture cache
    /// (which keys on size and mtime, so rewritten grid files refresh).
    pub fn show_local_path(&self, path: &std::path::Path) -> bool {
        match ui_common::load_local_texture(path) {
            Some(texture) => {
                if let Some(tilt) = self.current_tilt() {
                    tilt.set_texture(Some(&texture));
                    return true;
                }
                let tilt = TiltPicture::new();
                let (min_width, min_height) = *self.art_min.borrow();
                tilt.set_min_size(min_width, min_height);
                tilt.set_hexpand(true);
                tilt.set_vexpand(true);
                tilt.set_texture(Some(&texture));
                self.replace_art(tilt.upcast());
                true
            }
            None => false,
        }
    }

    /// The loading state: a centered spinner in the artwork well, so a card
    /// never shows an empty grey block while its picture downloads.
    pub fn show_spinner(&self) {
        let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        holder.set_valign(gtk::Align::Center);
        holder.set_halign(gtk::Align::Center);
        holder.set_hexpand(true);
        holder.set_vexpand(true);
        let spinner = adw::Spinner::new();
        spinner.set_width_request(32);
        spinner.set_height_request(32);
        holder.append(&spinner);
        self.replace_art(holder.upcast());
    }

    /// The no-artwork state: a stock icon above the game's initials.
    pub fn show_placeholder(&self, name: &str) {
        let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 8);
        placeholder.set_valign(gtk::Align::Center);
        placeholder.set_halign(gtk::Align::Center);
        placeholder.set_hexpand(true);
        placeholder.set_vexpand(true);
        let icon = gtk::Image::from_icon_name("image-missing-symbolic");
        icon.set_pixel_size(48);
        icon.add_css_class("dim-label");
        placeholder.append(&icon);
        let initials = gtk::Label::new(Some(&initials(name)));
        initials.add_css_class("title-2");
        initials.add_css_class("dim-label");
        placeholder.append(&initials);
        self.replace_art(placeholder.upcast());
    }

    fn install_hover(&self) {
        // The hover veil, Edit pill and bold caption show while the pointer
        // is over the card, or briefly when the card gains keyboard focus.
        // A focused card never loses focus while the dialog stays open, so
        // the focus peek fades out again after a few seconds instead of
        // sitting over the artwork the whole time.
        let pointer_in = Rc::new(Cell::new(false));
        let focus_in = Rc::new(Cell::new(false));
        let focus_expired = Rc::new(Cell::new(false));
        let focus_generation = Rc::new(Cell::new(0u32));
        let update: Rc<dyn Fn()> = {
            let pointer_in = pointer_in.clone();
            let focus_in = focus_in.clone();
            let focus_expired = focus_expired.clone();
            let layer = self.hover_layer.clone();
            let caption = self.caption.clone();
            let caption_pinned = self.caption_pinned.clone();
            Rc::new(move || {
                let active = pointer_in.get() || (focus_in.get() && !focus_expired.get());
                let opacity = if active { 1.0 } else { 0.0 };
                crate::animate_card_opacity(layer.upcast_ref(), opacity);
                if !caption_pinned.get() {
                    crate::animate_card_opacity(caption.upcast_ref(), opacity);
                }
            })
        };
        let motion = gtk::EventControllerMotion::new();
        {
            let pointer_in = pointer_in.clone();
            let update = update.clone();
            motion.connect_enter(move |_, _, _| {
                pointer_in.set(true);
                update();
            });
        }
        {
            let pointer_in = pointer_in.clone();
            let update = update.clone();
            motion.connect_leave(move |_| {
                pointer_in.set(false);
                update();
            });
        }
        self.button.add_controller(motion);

        let focus = gtk::EventControllerFocus::new();
        {
            let focus_in = focus_in.clone();
            let focus_expired = focus_expired.clone();
            let focus_generation = focus_generation.clone();
            let update = update.clone();
            focus.connect_enter(move |_| {
                focus_in.set(true);
                focus_expired.set(false);
                let generation = focus_generation.get() + 1;
                focus_generation.set(generation);
                update();
                let focus_in_for_timeout = focus_in.clone();
                let focus_expired_for_timeout = focus_expired.clone();
                let focus_generation_for_timeout = focus_generation.clone();
                let update_for_timeout = update.clone();
                gtk::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(3000),
                    move || {
                        if focus_generation_for_timeout.get() != generation
                            || !focus_in_for_timeout.get()
                        {
                            return;
                        }
                        focus_expired_for_timeout.set(true);
                        update_for_timeout();
                    },
                );
            });
        }
        {
            let focus_in = focus_in.clone();
            let focus_generation = focus_generation.clone();
            let update = update.clone();
            focus.connect_leave(move |_| {
                focus_in.set(false);
                focus_generation.set(focus_generation.get() + 1);
                update();
            });
        }
        self.button.add_controller(focus);
    }

    fn current_tilt(&self) -> Option<TiltPicture> {
        self.current_art
            .borrow()
            .clone()
            .and_then(|widget| widget.downcast::<TiltPicture>().ok())
    }

    fn replace_art(&self, widget: gtk::Widget) {
        if let Some(previous) = self.current_art.borrow_mut().replace(widget.clone()) {
            // unparent is the container-agnostic removal in GTK4 and works
            // everywhere GtkBox.remove did not take the old child off the
            // box (seen on GTK 4.24: every update added another picture).
            previous.unparent();
        }
        self.art_slot.append(&widget);
    }

    fn refresh_current_art(&self) {
        if let Some(widget) = self.current_art.borrow().clone()
            && let Ok(tilt) = widget.downcast::<TiltPicture>()
        {
            let (min_width, min_height) = *self.art_min.borrow();
            tilt.set_min_size(min_width, min_height);
        }
    }
}

pub(crate) fn initials(name: &str) -> String {
    let text = name
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .collect::<String>()
        .to_uppercase();
    if text.is_empty() {
        "?".to_string()
    } else {
        text
    }
}

/// The shared "Edit" label for every card that opens the artwork editor.
pub(crate) fn edit_label() -> String {
    tr("Edit")
}
