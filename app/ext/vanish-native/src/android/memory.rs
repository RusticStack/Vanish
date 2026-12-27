//! Memory the app no longer needs once nobody sees it.

use std::ffi::{c_int, c_void};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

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

/// The mark of a segment that may be written to; libc has no name for it.
const WRITABLE: u32 = 2;

struct State {
    active: bool,
    generation: u64,
    running: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    active: false,
    generation: 0,
    running: false,
});
static WAKE: Condvar = Condvar::new();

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
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    state.active = true;
    state.generation = state.generation.wrapping_add(1);
    if state.running {
        WAKE.notify_all();
        return;
    }
    state.running = true;
    drop(state);
    if std::thread::Builder::new().spawn(worker).is_err() {
        let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        state.running = false;
    }
}

/// Stops any waiting memory release immediately when a screen becomes visible again.
pub fn cancel() {
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    if state.active {
        state.active = false;
        WAKE.notify_all();
    }
}

fn worker() {
    let mut step = 0;
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut stay = state.generation;
    let mut deadline = Instant::now() + AFTER[step];
    loop {
        if !state.active {
            state.running = false;
            return;
        }
        if state.generation != stay {
            stay = state.generation;
            step = 0;
            deadline = Instant::now() + AFTER[step];
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            drop(state);
            if super::lock().visible {
                state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
                if !state.active || state.generation == stay {
                    state.running = false;
                    return;
                }
                stay = state.generation;
                step = 0;
                deadline = Instant::now() + AFTER[step];
                continue;
            }
            if allocator::mallopt(PURGE_ALL, 0) == 0 {
                allocator::mallopt(PURGE, 0);
            }
            unmap_program();
            step += 1;
            state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            if step >= AFTER.len() && state.generation == stay {
                state.running = false;
                return;
            }
            if state.generation == stay {
                deadline = Instant::now() + AFTER[step];
            }
            continue;
        }
        let (next, _) = WAKE
            .wait_timeout(state, remaining)
            .unwrap_or_else(PoisonError::into_inner);
        state = next;
    }
}

/// Lets go of the program itself, half of what a hidden app holds: it lies unchanged in the
/// APK, and a quiet connection soon has back the little it runs.
#[allow(unsafe_code, reason = "only the loader knows where the program lies")]
fn unmap_program() {
    unsafe extern "C" fn library(
        info: *mut libc::dl_phdr_info,
        _: libc::size_t,
        _: *mut c_void,
    ) -> c_int {
        // SAFETY: the loader passes a library it has loaded, headers included.
        let (base, headers) = unsafe {
            let info = &*info;
            if info.dlpi_phdr.is_null() {
                return 0;
            }
            let headers = std::slice::from_raw_parts(info.dlpi_phdr, info.dlpi_phnum.into());
            (info.dlpi_addr as usize, headers)
        };
        let parts = || {
            headers
                .iter()
                .filter(|part| part.p_type == libc::PT_LOAD)
                .map(|part| {
                    let start = base + part.p_vaddr as usize;
                    (part.p_flags, start..start + part.p_memsz as usize)
                })
        };
        let own = give_back as *const () as usize;
        if !parts().any(|(_, at)| at.contains(&own)) {
            return 0;
        }
        // SAFETY: asks for a number.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        for (flags, at) in parts() {
            let (from, to) = (at.start.next_multiple_of(page), at.end / page * page);
            // What was never writable is as it is in the file, and comes back from there.
            if flags & WRITABLE == 0 && from < to {
                // SAFETY: whole pages of a segment that nothing ever wrote to.
                unsafe { libc::madvise(from as *mut c_void, to - from, libc::MADV_DONTNEED) };
            }
        }
        1
    }
    // SAFETY: the callback keeps nothing it is given.
    unsafe { libc::dl_iterate_phdr(Some(library), std::ptr::null_mut()) };
}
