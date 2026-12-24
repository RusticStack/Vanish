//! Windows gives the pixels of any window.

use std::io::Cursor;

use xcap::Window;
use xcap::image::{DynamicImage, ImageFormat};

use super::{SnapShot, SnapShotWay, SnapShotWindow};

/// What a message can say about a window, in UTF-16 units.
const MAX_APP: usize = 255;
const MAX_TITLE: usize = 1000;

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
    let picture = window
        .capture_image()
        .map_err(|error| format!("Windows gave no picture of it: {error}"))?;
    // Some programs leave the opacity of what they draw at zero.
    let picture = DynamicImage::ImageRgba8(picture).into_rgb8();
    let mut bytes = Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|error| format!("The picture could not be made: {error}"))?;
    Ok(Some(SnapShot {
        bytes: bytes.into_inner(),
        window: about(&window),
    }))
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
    fn a_long_title_is_cut_between_characters() {
        assert_eq!(cut("  tides.txt ", 20), "tides.txt");
        assert_eq!(cut("ab🌈c", 3), "ab");
        assert_eq!(cut("ab🌈c", 4), "ab🌈");
    }
}
