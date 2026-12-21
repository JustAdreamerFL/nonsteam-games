//! Keyboard helpers for the add flow: Enter activates the focused button or
//! runs the page's primary action, arrow keys walk grids of focusable items
//! along their real allocations, and Return on a focused row picks it.

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use libadwaita::prelude::NavigationPageExt;
use std::cell::Cell;
use std::rc::Rc;

use crate::grid_keys::{Cell as GridCell, Direction, neighbour};

#[cfg(debug_assertions)]
pub(crate) fn trace(message: &str) {
    if std::env::var_os("NONSTEAM_TRACE_FLOW").is_some() {
        eprintln!("FLOW {message}");
    }
}

#[cfg(not(debug_assertions))]
#[allow(dead_code)]
pub(crate) fn trace(_message: &str) {}

pub(crate) fn is_return(key: gdk::Key) -> bool {
    matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
}

/// Move keyboard focus to `widget` once the page it lives on can take it, and
/// keep trying for a few seconds because a page push transition can reset
/// focus after the first request. This is what makes Enter flow through the
/// wizard without a click: the next card or button already owns focus when
/// the page settles.
/// Run `callback` when `widget` can actually take focus or be scrolled:
/// once it is mapped, and again when its containing AdwNavigationPage has
/// finished its push transition (`shown`), because the transition itself
/// resets focus to the page. No polling timer is needed. A capture-phase
/// pointer press cancels the pending callback, so a scrollbar drag is never
/// interrupted by a late focus grab.
pub(crate) fn when_widget_ready(widget: &gtk::Widget, callback: Rc<dyn Fn()>) {
    let cancelled = Rc::new(Cell::new(false));
    let attached = Rc::new(Cell::new(false));
    let widget_weak = widget.downgrade();
    let attach_cancel = {
        let widget_weak = widget_weak.clone();
        let cancelled = cancelled.clone();
        let attached = attached.clone();
        move || {
            if attached.get() {
                return;
            }
            let Some(widget) = widget_weak.upgrade() else {
                return;
            };
            let Some(root) = widget.root() else {
                return;
            };
            attached.set(true);
            let press = gtk::GestureClick::new();
            press.set_propagation_phase(gtk::PropagationPhase::Capture);
            let cancelled = cancelled.clone();
            press.connect_pressed(move |gesture, _, _, _| {
                cancelled.set(true);
                gesture.set_state(gtk::EventSequenceState::Denied);
            });
            root.add_controller(press);
        }
    };
    let fire: Rc<dyn Fn()> = {
        let widget_weak = widget_weak.clone();
        let cancelled = cancelled.clone();
        let attach_cancel = attach_cancel.clone();
        Rc::new(move || {
            let Some(widget_for_fire) = widget_weak.upgrade() else {
                return;
            };
            if cancelled.get() || widget_for_fire.root().is_none() {
                return;
            }
            attach_cancel();
            if widget_for_fire.is_mapped() && widget_for_fire.is_sensitive() {
                callback();
            }
        })
    };
    widget.connect_map({
        let fire = fire.clone();
        move |_| {
            let fire = fire.clone();
            glib::idle_add_local_once(move || fire());
        }
    });
    // The page push animation can move focus back to the page after the
    // widget was already mapped; its `shown` signal fires when the slide is
    // done, which is the right moment for the focus or scroll to land.
    if let Some(page) = widget
        .ancestor(libadwaita::NavigationPage::static_type())
        .and_then(|ancestor| ancestor.downcast::<libadwaita::NavigationPage>().ok())
    {
        page.connect_shown({
            let fire = fire.clone();
            move |_| {
                let fire = fire.clone();
                glib::idle_add_local_once(move || fire());
            }
        });
    }
    if widget.is_mapped() {
        let fire = fire.clone();
        glib::idle_add_local_once(move || fire());
    }
}

pub(crate) fn focus_when_ready(widget: gtk::Widget, label: &'static str) {
    #[cfg(not(debug_assertions))]
    let _ = label;
    let widget_weak = widget.downgrade();
    let callback: Rc<dyn Fn()> = Rc::new(move || {
        let Some(widget_for_focus) = widget_weak.upgrade() else {
            return;
        };
        if widget_for_focus.root().is_none() {
            #[cfg(debug_assertions)]
            trace(&format!("focus {label} gone"));
            return;
        }
        if widget_for_focus.has_focus() {
            #[cfg(debug_assertions)]
            trace(&format!("focus {label} ok"));
            return;
        }
        if widget_for_focus.is_mapped() && widget_for_focus.is_sensitive() {
            widget_for_focus.grab_focus();
            #[cfg(debug_assertions)]
            trace(&format!("focus {label} ok"));
        }
    });
    when_widget_ready(&widget, callback);
}

pub(crate) fn arrow_direction(key: gdk::Key) -> Option<Direction> {
    match key {
        gdk::Key::Left => Some(Direction::Left),
        gdk::Key::Right => Some(Direction::Right),
        gdk::Key::Up => Some(Direction::Up),
        gdk::Key::Down => Some(Direction::Down),
        _ => None,
    }
}

/// The widget that currently owns keyboard focus inside the window holding
/// `widget`. Dialog content lives in its own window, so its root is a window.
pub(crate) fn focused_widget(widget: &impl IsA<gtk::Widget>) -> Option<gtk::Widget> {
    let root = widget.upcast_ref::<gtk::Widget>().root()?;
    let window = root.downcast::<gtk::Window>().ok()?;
    gtk::prelude::RootExt::focus(&window)
}

/// True when the keyboard focus is `ancestor` itself or one of its
/// descendants (an EntryRow keeps focus on the inner text widget).
pub(crate) fn focus_is_within(ancestor: &impl IsA<gtk::Widget>) -> bool {
    let Some(focus) = focused_widget(ancestor) else {
        return false;
    };
    let ancestor = ancestor.upcast_ref::<gtk::Widget>();
    focus == *ancestor || focus.is_ancestor(ancestor)
}

/// Make plain Return activate a focused GtkButton (and ToggleButton) in every
/// widget under `root`. GTK4 buttons only react to Space on their own, and
/// the add flow should move forward with Enter everywhere. Capture phase and
/// propagation stop keep the button from firing twice through its own path.
pub(crate) fn install_enter_activates_button(root: &impl IsA<gtk::Widget>) {
    let root_widget: gtk::Widget = root.clone().upcast();
    let root_for_keys = root_widget.clone();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if !is_return(key) || state.intersects(gtk::accelerator_get_default_mod_mask()) {
            return glib::Propagation::Proceed;
        }
        let Some(focus) = focused_widget(&root_for_keys) else {
            #[cfg(debug_assertions)]
            trace("enter key without focus");
            return glib::Propagation::Proceed;
        };
        #[cfg(debug_assertions)]
        let focus_type = focus.type_().name().to_string();
        if let Ok(button) = focus.downcast::<gtk::Button>()
            && button.is_sensitive()
        {
            #[cfg(debug_assertions)]
            trace(&format!(
                "enter button {} {}x{}",
                button.type_().name(),
                button.width(),
                button.height()
            ));
            button.emit_clicked();
            return glib::Propagation::Stop;
        }
        #[cfg(debug_assertions)]
        trace(&format!("enter key focus not button {focus_type}"));
        glib::Propagation::Proceed
    });
    root_widget.add_controller(keys);
}

/// Run `action` when plain Return is pressed while focus is inside `widget`.
pub(crate) fn install_return_action<W: IsA<gtk::Widget>>(widget: &W, action: Rc<dyn Fn()>) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if is_return(key) && !state.intersects(gtk::accelerator_get_default_mod_mask()) {
            action();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    widget.add_controller(keys);
}

/// Arrow keys move focus between `items` following their real geometry
/// inside `container`. The items themselves keep their stock focus ring.
pub(crate) fn install_grid_arrow_keys<W>(
    container: &impl IsA<gtk::Widget>,
    items: Rc<std::cell::RefCell<Vec<W>>>,
) where
    W: IsA<gtk::Widget> + 'static,
{
    let container_widget: gtk::Widget = container.clone().upcast();
    let container_for_keys = container_widget.clone();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if state.intersects(gtk::accelerator_get_default_mod_mask()) {
            return glib::Propagation::Proceed;
        }
        let Some(direction) = arrow_direction(key) else {
            return glib::Propagation::Proceed;
        };
        let items_now = items.borrow();
        let Some(current) = items_now.iter().position(|item| item.has_focus()) else {
            return glib::Propagation::Proceed;
        };
        let cells: Vec<GridCell> = items_now
            .iter()
            .map(|item| match item.compute_bounds(&container_for_keys) {
                Some(rect) => (
                    f64::from(rect.x()),
                    f64::from(rect.y()),
                    f64::from(rect.width()),
                    f64::from(rect.height()),
                ),
                None => (0.0, 0.0, 0.0, 0.0),
            })
            .collect();
        if let Some(target) = neighbour(&cells, current, direction) {
            items_now[target].grab_focus();
            #[cfg(debug_assertions)]
            trace(&format!("arrow {current}->{target}"));
        }
        glib::Propagation::Stop
    });
    container_widget.add_controller(keys);
}

/// Vertical list navigation for rows that are added dynamically: Up and Down
/// move focus to the previous or next row even when the listbox selection
/// mode itself is none.
pub(crate) fn install_vertical_arrow_keys<W>(
    container: &impl IsA<gtk::Widget>,
    items: Rc<std::cell::RefCell<Vec<W>>>,
) where
    W: IsA<gtk::Widget> + 'static,
{
    let container_widget: gtk::Widget = container.clone().upcast();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if state.intersects(gtk::accelerator_get_default_mod_mask()) {
            return glib::Propagation::Proceed;
        }
        let delta = match key {
            gdk::Key::Up => -1isize,
            gdk::Key::Down => 1,
            _ => return glib::Propagation::Proceed,
        };
        let items_now = items.borrow();
        let Some(current) = items_now.iter().position(|item| item.has_focus()) else {
            return glib::Propagation::Proceed;
        };
        let next = current as isize + delta;
        if next >= 0 && (next as usize) < items_now.len() {
            items_now[next as usize].grab_focus();
            #[cfg(debug_assertions)]
            trace(&format!("list arrow {current}->{next}"));
        }
        glib::Propagation::Stop
    });
    container_widget.add_controller(keys);
}
