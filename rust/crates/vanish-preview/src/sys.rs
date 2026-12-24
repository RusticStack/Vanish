//! The one Win32 call without a safe wrapper.
#![allow(unsafe_code)]

use std::io;
use std::os::windows::io::{AsHandle, AsRawHandle as _, BorrowedHandle};

use windows_sys::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation};

/// A handle that programs started meanwhile inherit.
pub(crate) struct Inherited<'a>(BorrowedHandle<'a>);

impl<'a> Inherited<'a> {
    pub(crate) fn new(handle: &'a impl AsHandle) -> io::Result<Self> {
        let inherited = Self(handle.as_handle());
        if inherited.set(HANDLE_FLAG_INHERIT) {
            Ok(inherited)
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn set(&self, flags: u32) -> bool {
        // SAFETY: the borrow keeps the handle open, and the call only changes its flags.
        unsafe {
            SetHandleInformation(
                self.0.as_raw_handle() as HANDLE,
                HANDLE_FLAG_INHERIT,
                flags,
            ) != 0
        }
    }
}

impl Drop for Inherited<'_> {
    fn drop(&mut self) {
        if !self.set(0) {
            tracing::warn!("a pipe of the preview browser stays open to other programs");
        }
    }
}
