//! Memory the app no longer needs once nobody sees it.

use std::ffi::c_int;
use std::time::Duration;

/// The screen's last work is done by then.
const AFTER: Duration = Duration::from_secs(3);

/// What Android's allocator is asked for: everything (Android 14), else what is quick to give.
const PURGE_ALL: c_int = -104;
const PURGE: c_int = -101;

#[allow(unsafe_code, reason = "libc declares no mallopt for Android")]
mod allocator {
    use std::ffi::c_int;

    unsafe extern "C" {
        /// Android 8 and newer. An option it does not know does nothing and gives 0.
        pub safe fn mallopt(option: c_int, value: c_int) -> c_int;
    }
}

/// Gives freed memory back to the phone, which otherwise keeps it for the next use: a small
/// process is the last one Android ends. Nothing happens if a screen shows again before.
pub fn give_back() {
    std::thread::spawn(|| {
        std::thread::sleep(AFTER);
        if !super::lock().visible && allocator::mallopt(PURGE_ALL, 0) == 0 {
            allocator::mallopt(PURGE, 0);
        }
    });
}
