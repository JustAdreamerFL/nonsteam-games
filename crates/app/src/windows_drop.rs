//! Native Windows file drops for the main window and the Add Game dialog.
//!
//! GTK's own OLE drop target did not accept files dragged from Explorer on
//! Windows, so this module registers its own `IDropTarget` on the top-level
//! window. Explorer then reports hovering (DragEnter/DragOver/DragLeave), so
//! the drop overlay can show, and hands the `CF_HDROP` paths over on Drop.
//! If registration fails it falls back to the legacy `DragAcceptFiles`
//! `WM_DROPFILES` path, which only reports the drop itself.

use gdk4_win32::Win32Surface;
use gdk4_win32::prelude::*;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINTL, WPARAM};
use windows_sys::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL};
use windows_sys::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT_COPY, OleInitialize, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, GWLP_WNDPROC, SetWindowLongPtrW, WM_DROPFILES, WNDPROC,
};

const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const IID_IUNKNOWN: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_IDROPTARGET: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x0000_0122,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

static OLD_WNDPROC: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    /// Shows or hides the main window's drop hint while a drag hovers.
    static HOVER: RefCell<Option<Rc<dyn Fn(bool)>>> = const { RefCell::new(None) };
    /// Keeps the registered COM drop target alive for the window's lifetime.
    static OLE_TARGET: RefCell<Option<Box<DropTarget>>> = const { RefCell::new(None) };
}

type Guid = windows_sys::core::GUID;

fn guid_eq(left: &Guid, right: &Guid) -> bool {
    left.data1 == right.data1
        && left.data2 == right.data2
        && left.data3 == right.data3
        && left.data4 == right.data4
}

/// `IDropTarget` vtable layout (oleidl.h): IUnknown's three methods followed
/// by DragEnter, DragOver, DragLeave and Drop.
#[repr(C)]
struct IDropTargetVtbl {
    query_interface:
        unsafe extern "system" fn(*mut DropTarget, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut DropTarget) -> u32,
    release: unsafe extern "system" fn(*mut DropTarget) -> u32,
    drag_enter:
        unsafe extern "system" fn(*mut DropTarget, *mut c_void, u32, POINTL, *mut u32) -> i32,
    drag_over: unsafe extern "system" fn(*mut DropTarget, u32, POINTL, *mut u32) -> i32,
    drag_leave: unsafe extern "system" fn(*mut DropTarget) -> i32,
    drop_target:
        unsafe extern "system" fn(*mut DropTarget, *mut c_void, u32, POINTL, *mut u32) -> i32,
}

/// The first four entries of `IDataObject`'s vtable: IUnknown then GetData.
#[repr(C)]
struct IDataObjectVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_data: unsafe extern "system" fn(*mut c_void, *mut FORMATETC, *mut STGMEDIUM) -> i32,
}

#[repr(C)]
struct DropTarget {
    vtbl: *const IDropTargetVtbl,
    refs: Cell<u32>,
}

static VTBL: IDropTargetVtbl = IDropTargetVtbl {
    query_interface: target_query_interface,
    add_ref: target_add_ref,
    release: target_release,
    drag_enter: target_drag_enter,
    drag_over: target_drag_over,
    drag_leave: target_drag_leave,
    drop_target: target_drop,
};

unsafe extern "system" fn target_query_interface(
    this: *mut DropTarget,
    riid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_NOINTERFACE;
    }
    unsafe {
        if riid.is_null() {
            *out = std::ptr::null_mut();
            return E_NOINTERFACE;
        }
        let id = *riid;
        if guid_eq(&id, &IID_IUNKNOWN) || guid_eq(&id, &IID_IDROPTARGET) {
            *out = this as *mut c_void;
            target_add_ref(this);
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn target_add_ref(this: *mut DropTarget) -> u32 {
    let target = unsafe { &*this };
    let count = target.refs.get() + 1;
    target.refs.set(count);
    count
}

unsafe extern "system" fn target_release(this: *mut DropTarget) -> u32 {
    let target = unsafe { &*this };
    let count = target.refs.get().saturating_sub(1);
    target.refs.set(count);
    count
}

unsafe extern "system" fn target_drag_enter(
    _this: *mut DropTarget,
    data_obj: *mut c_void,
    _key_state: u32,
    _point: POINTL,
    effect: *mut u32,
) -> i32 {
    if !effect.is_null() {
        unsafe { *effect = DROPEFFECT_COPY };
    }
    if !data_obj.is_null() {
        set_hover(true);
    }
    S_OK
}

unsafe extern "system" fn target_drag_over(
    _this: *mut DropTarget,
    _key_state: u32,
    _point: POINTL,
    effect: *mut u32,
) -> i32 {
    if !effect.is_null() {
        unsafe { *effect = DROPEFFECT_COPY };
    }
    S_OK
}

unsafe extern "system" fn target_drag_leave(_this: *mut DropTarget) -> i32 {
    set_hover(false);
    S_OK
}

unsafe extern "system" fn target_drop(
    _this: *mut DropTarget,
    data_obj: *mut c_void,
    _key_state: u32,
    _point: POINTL,
    effect: *mut u32,
) -> i32 {
    if !effect.is_null() {
        unsafe { *effect = DROPEFFECT_COPY };
    }
    set_hover(false);
    if !data_obj.is_null()
        && let Some(path) = unsafe { path_from_data_object(data_obj) }
    {
        let _ = crate::window_drop(path);
    }
    S_OK
}

fn set_hover(visible: bool) {
    HOVER.with(|slot| {
        if let Some(callback) = slot.borrow().as_ref() {
            callback(visible);
        }
    });
}

/// Extract the first dropped path from `IDataObject::GetData(CF_HDROP)`.
unsafe fn path_from_data_object(data_obj: *mut c_void) -> Option<PathBuf> {
    unsafe {
        let vtbl = *(data_obj as *const *const IDataObjectVtbl);
        if vtbl.is_null() {
            return None;
        }
        let get_data = (*vtbl).get_data;
        let mut format = FORMATETC {
            cfFormat: CF_HDROP,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL as u32,
        };
        let mut medium: STGMEDIUM = std::mem::zeroed();
        let hr = get_data(data_obj, &mut format, &mut medium);
        if hr < 0 {
            return None;
        }
        let path = hdrop_path(medium.u.hGlobal as HDROP);
        ReleaseStgMedium(&mut medium);
        path
    }
}

unsafe fn hdrop_path(hdrop: HDROP) -> Option<PathBuf> {
    unsafe {
        let len = DragQueryFileW(hdrop, 0, std::ptr::null_mut(), 0);
        if len == 0 {
            return None;
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let copied = DragQueryFileW(hdrop, 0, buffer.as_mut_ptr(), buffer.len() as u32);
        if copied == 0 {
            return None;
        }
        let wide = &buffer[..copied as usize];
        let path = PathBuf::from(std::ffi::OsString::from_wide(wide));
        // A folder dropped from Explorer arrives as the folder itself; the
        // app needs a file, so ignore directories instead of opening Add
        // Game with one.
        if path.is_file() { Some(path) } else { None }
    }
}

pub fn install(window: &gtk::Window, hover: Rc<dyn Fn(bool)>) {
    HOVER.with(|slot| *slot.borrow_mut() = Some(hover));
    let Some(surface) = window.surface() else {
        return;
    };
    let Ok(win32_surface) = surface.downcast::<Win32Surface>() else {
        return;
    };
    let hwnd = win32_surface.handle().0 as HWND;
    if hwnd.is_null() {
        return;
    }
    // GTK's own OLE target is replaced by ours; when registration fails the
    // legacy WM_DROPFILES path is used instead.
    unsafe {
        let _ = RevokeDragDrop(hwnd);
        OleInitialize(std::ptr::null());
        let mut target = Box::new(DropTarget {
            vtbl: &VTBL as *const IDropTargetVtbl,
            refs: Cell::new(1),
        });
        let ptr = (&mut *target) as *mut DropTarget as *mut c_void;
        let hr = RegisterDragDrop(hwnd, ptr);
        if hr >= 0 {
            OLE_TARGET.with(|slot| *slot.borrow_mut() = Some(target));
        } else {
            DragAcceptFiles(hwnd, 1);
        }
        // Also subclass when OLE registration succeeded, so the mouse back
        // button (WM_XBUTTONDOWN with XBUTTON1) can pop the current
        // navigation page or close the topmost dialog. OLE's procedure stays
        // in the chain through CallWindowProcW.
        let old = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wnd_proc as *const () as isize);
        if old != 0 {
            OLD_WNDPROC.store(old, Ordering::SeqCst);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    const WM_XBUTTONDOWN: u32 = 0x020B;
    const WM_XBUTTONUP: u32 = 0x020C;
    const XBUTTON1: usize = 1;
    if (msg == WM_XBUTTONDOWN || msg == WM_XBUTTONUP) && ((wparam >> 16) & 0xFFFF) == XBUTTON1 {
        if msg == WM_XBUTTONDOWN {
            crate::mouse_back();
        }
        return 1;
    }
    if msg == WM_DROPFILES {
        let hdrop = wparam as HDROP;
        if let Some(path) = unsafe { hdrop_path(hdrop) } {
            let _ = crate::window_drop(path);
        }
        unsafe { DragFinish(hdrop) };
        return 0;
    }
    let old = OLD_WNDPROC.load(Ordering::SeqCst);
    if old == 0 {
        return 0;
    }
    let old_proc: WNDPROC = unsafe { std::mem::transmute(old) };
    unsafe { CallWindowProcW(old_proc, hwnd, msg, wparam, lparam) }
}
