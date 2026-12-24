//! Windows gives the pixels of any window.

use std::io::Cursor;
use std::sync::mpsc;
use std::time::Duration;

use xcap::Window;
use xcap::image::{DynamicImage, ImageFormat};

use super::{SnapShot, SnapShotWay, SnapShotWindow};

/// What a message can say about a window, in UTF-16 units.
const MAX_APP: usize = 255;
const MAX_TITLE: usize = 1000;
/// Windows waits for the window to draw itself, and one whose program hangs never does.
const PATIENCE: Duration = Duration::from_secs(5);

pub fn way() -> SnapShotWay {
    SnapShotWay::Window
}

pub fn windows() -> Result<Vec<SnapShotWindow>, String> {
    let windows = of_others()?;
    let named = windows.iter().filter_map(about);
    Ok(named.filter(|window| !window.title.is_empty()).collect())
}

pub fn take(id: Option<u32>) -> Result<Option<SnapShot>, String> {
    let mut windows = of_others()?.into_iter();
    let window = match id {
        Some(id) => windows
            .find(|window| window.id().is_ok_and(|found| found == id))
            .ok_or("That window is closed or minimized.")?,
        None => match windows.find(|window| window.is_focused().unwrap_or(false)) {
            Some(window) => window,
            None => return Ok(None),
        },
    };
    let shown = about(&window);
    let picture = within(PATIENCE, move || window.capture_image())
        .ok_or("That window does not answer. Its app is busy or hangs.")?
        .map_err(|error| format!("Windows gave no picture of it: {error}"))?;
    // Some programs leave the opacity of what they draw at zero.
    let picture = DynamicImage::ImageRgba8(picture).into_rgb8();
    let mut bytes = Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|error| format!("The picture could not be made: {error}"))?;
    Ok(Some(SnapShot {
        bytes: bytes.into_inner(),
        window: shown,
    }))
}

/// What `work` gives, or None when it takes too long. It is then left to itself.
fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tell, answer) = mpsc::channel();
    std::thread::spawn(move || {
        // Nobody waits any more after the limit.
        let _ = tell.send(work());
    });
    answer.recv_timeout(limit).ok()
}

/// The windows on the screen that are not Vanish's, the one in front first.
fn of_others() -> Result<Vec<Window>, String> {
    let own = std::process::id();
    let mut windows =
        Window::all().map_err(|error| format!("Windows did not name its windows: {error}"))?;
    windows.retain(|window| {
        window.pid().is_ok_and(|pid| pid != own) && !window.is_minimized().unwrap_or(true)
    });
    Ok(windows)
}

fn about(window: &Window) -> Option<SnapShotWindow> {
    let title = cut(&window.title().unwrap_or_default(), MAX_TITLE);
    let app = cut(&window.app_name().unwrap_or_default(), MAX_APP);
    Some(SnapShotWindow {
        id: window.id().ok()?,
        app: if app.is_empty() {
            "Unknown app".to_owned()
        } else {
            app
        },
        title,
    })
}

fn cut(text: &str, most: usize) -> String {
    let mut left = most;
    text.trim()
        .chars()
        .take_while(|c| {
            let fits = c.len_utf16() <= left;
            left = left.saturating_sub(c.len_utf16());
            fits
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_hangs_is_not_waited_for() {
        let (hold, held) = mpsc::channel::<()>();
        assert!(within(Duration::from_millis(20), move || held.recv()).is_none());
        drop(hold);
        assert_eq!(within(Duration::from_secs(60), || 7), Some(7));
    }

    #[test]
    fn a_long_title_is_cut_between_characters() {
        assert_eq!(cut("  tides.txt ", 20), "tides.txt");
        assert_eq!(cut("ab🌈c", 3), "ab");
        assert_eq!(cut("ab🌈c", 4), "ab🌈");
    }
}
