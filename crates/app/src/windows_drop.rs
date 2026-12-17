//! Native Windows file drops for the Add Game dialog.
//!
//! GTK's own OLE drop target did not accept files dragged from Explorer on
//! Windows, while the same widget-level target works on Linux. This registers
//! the window with `DragAcceptFiles` and subclasses its WndProc so Explorer's
//! `WM_DROPFILES` reaches the Add Game dialog, which has its own drop handler
//! registered while it is open.

use gdk4_win32::Win32Surface;
use gdk4_win32::prelude::*;
use gtk::prelude::*;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Ole::RevokeDragDrop;
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, GWLP_WNDPROC, SetWindowLongPtrW, WM_DROPFILES, WNDPROC,
};

static OLD_WNDPROC: AtomicIsize = AtomicIsize::new(0);

pub fn install(window: &gtk::Window) {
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
    // GTK's OLE target is not used on Windows (the dialog only installs its
    // GTK drop targets on other platforms), so make sure no stale registration
    // keeps Explorer from using the WM_DROPFILES path.
    unsafe {
        let _ = RevokeDragDrop(hwnd);
        DragAcceptFiles(hwnd, 1);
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
    if msg == WM_DROPFILES {
        let hdrop = wparam as windows_sys::Win32::UI::Shell::HDROP;
        let count = unsafe { DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0) };
        if count > 0 {
            let len = unsafe { DragQueryFileW(hdrop, 0, std::ptr::null_mut(), 0) };
            if len > 0 {
                let mut buf = vec![0u16; len as usize + 1];
                let copied =
                    unsafe { DragQueryFileW(hdrop, 0, buf.as_mut_ptr(), buf.len() as u32) };
                if copied > 0 {
                    let path = std::ffi::OsString::from_wide(&buf[..copied as usize]);
                    let _ = crate::add_dialog::external_drop(PathBuf::from(path));
                }
            }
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
