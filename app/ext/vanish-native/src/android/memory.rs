//! Memory the app no longer needs once nobody sees it.

use std::ffi::c_int;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// When something was let go: the screen's last work is done; the screen dropped the open chat
/// (shell/away.ts); the client dropped its messages (`RELEASE_AFTER`).
const AFTER: [Duration; 3] = [
    Duration::from_secs(3),
    Duration::from_secs(5 * 60 + 5),
    Duration::from_secs(5 * 60 + 5),
];

/// What Android's allocator is asked for: everything (Android 14), else what is quick to give.
const PURGE_ALL: c_int = -104;
const PURGE: c_int = -101;

/// Counts the times the app went out of sight.
static STAY: AtomicU64 = AtomicU64::new(0);

#[allow(unsafe_code, reason = "libc declares no mallopt for Android")]
mod allocator {
    use std::ffi::c_int;

    unsafe extern "C" {
        /// Android 8 and newer. An option it does not know does nothing and gives 0.
        pub safe fn mallopt(option: c_int, value: c_int) -> c_int;
    }
}

/// Gives freed memory back to the phone, which otherwise keeps it for the next use: a small
/// process is the last one Android ends. Stops once a screen shows again.
pub fn give_back() {
    let stay = STAY.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        for pause in AFTER {
            std::thread::sleep(pause);
            if super::lock().visible || STAY.load(Ordering::Relaxed) != stay {
                return;
            }
            if allocator::mallopt(PURGE_ALL, 0) == 0 {
                allocator::mallopt(PURGE, 0);
            }
        }
    });
}
