//! Windows tells windows, not consoles, that the session ends: a program that uses any window
//! function gets no console event for it. So a hidden window listens.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ptr;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW,
    WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW,
};

thread_local! {
    static ENDING: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// Calls `ending` when the session really ends, and lets Windows go on when it returns.
pub(crate) fn watch(ending: impl FnMut() + Send + 'static) {
    let started = std::thread::Builder::new()
        .name("session-end".to_owned())
        .stack_size(128 * 1024)
        .spawn(move || {
            ENDING.with(|slot| *slot.borrow_mut() = Some(Box::new(ending)));
            if !listen() {
                let error = std::io::Error::last_os_error();
                tracing::warn!(%error, "cannot listen for the end of the Windows session");
            }
        });
    if let Err(error) = started {
        tracing::warn!(%error, "cannot listen for the end of the Windows session");
    }
}

fn listen() -> bool {
    let class: Vec<u16> = "VanishSessionEnd\0".encode_utf16().collect();
    let description = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(answer),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: ptr::null_mut(),
        hIcon: ptr::null_mut(),
        hCursor: ptr::null_mut(),
        hbrBackground: ptr::null_mut(),
        lpszMenuName: ptr::null(),
        lpszClassName: class.as_ptr(),
    };
    // SAFETY: the class name outlives both calls, and Windows copies it. A top-level window that is
    // never shown gets the session messages; a message-only window would not.
    let window = unsafe {
        if RegisterClassW(&raw const description) == 0 {
            return false;
        }
        CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    if window.is_null() {
        return false;
    }
    let mut message = MSG::default();
    // SAFETY: `message` is valid for writing, and this thread owns the window.
    unsafe {
        while GetMessageW(&raw mut message, ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&raw const message);
        }
    }
    true
}

/// # Safety
/// Called by Windows with the arguments of a window message.
unsafe extern "system" fn answer(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wparam != 0 {
                ENDING.with(|slot| {
                    if let Ok(mut ending) = slot.try_borrow_mut()
                        && let Some(ending) = ending.as_mut()
                    {
                        ending();
                    }
                });
            }
            0
        }
        // SAFETY: the arguments are passed on unchanged.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
