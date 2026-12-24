//! Pictures of a page as it is now.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::json;
use tokio::time::Instant;

use crate::cdp::Session;
use crate::page::{Argument, MAIN, Page, PageError, Size, World};

const SHRINK: &str = include_str!("shrinkImage.js");
const SHRINK_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy)]
pub(crate) enum Format {
    Png,
    /// With its quality.
    Jpeg(u32),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Still {
    pub(crate) format: Format,
    /// Made smaller to fit; not while a dialog keeps the page from running anything.
    pub(crate) max: Option<Size>,
    pub(crate) timeout: Duration,
}

/// The size of a JPEG picture.
fn jpeg_size(bytes: &[u8]) -> Option<Size> {
    let mut rest = bytes.strip_prefix(&[0xff, 0xd8])?;
    loop {
        rest = rest.strip_prefix(&[0xff])?;
        while let Some(more) = rest.strip_prefix(&[0xff]) {
            rest = more;
        }
        let (&marker, after) = rest.split_first()?;
        rest = after;
        match marker {
            0xd9 | 0xda => return None,
            0x01 | 0xd0..=0xd7 => continue,
            _ => {}
        }
        let (length, _) = rest.split_first_chunk::<2>()?;
        let (segment, after) = rest.split_at_checked(usize::from(u16::from_be_bytes(*length)))?;
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let number = |at: usize| {
                let bytes = segment.get(at..at + 2)?;
                Some(u32::from(*bytes.first()?) << 8 | u32::from(*bytes.get(1)?))
            };
            let (height, width) = (number(3)?, number(5)?);
            return (width > 0 && height > 0).then_some(Size { width, height });
        }
        rest = after;
    }
}

/// The size of a picture as the browser sends it.
pub(crate) fn encoded_size(encoded: &str, format: Format) -> Option<Size> {
    match format {
        Format::Jpeg(_) => jpeg_size(&STANDARD.decode(encoded).ok()?),
        Format::Png => {
            let header = STANDARD.decode(encoded.get(..32)?).ok()?;
            let number = |at: usize| {
                let bytes = header.get(at..at + 4)?.try_into().ok()?;
                Some(u32::from_be_bytes(bytes))
            };
            Some(Size {
                width: number(16)?,
                height: number(20)?,
            })
        }
    }
}

/// Lets the page's browser make a picture smaller. Never a scaled clip: Chromium mirrors the top
/// left of the page into a `backdrop-filter` in any capture it shrinks.
pub(crate) async fn shrink(
    page: &Page,
    encoded: &str,
    format: Format,
    size: Size,
) -> Result<String, PageError> {
    let mut arguments = vec![
        Argument::from(encoded),
        Argument::from(match format {
            Format::Png => "image/png",
            Format::Jpeg(_) => "image/jpeg",
        }),
        Argument::from(size.width),
        Argument::from(size.height),
    ];
    if let Format::Jpeg(quality) = format {
        arguments.push(Argument::from(f64::from(quality) / 100.0));
    }
    let world = page.world(MAIN, World::Own).await?;
    world.call(SHRINK, arguments).await
}

/// What the page shows, as the browser encodes it.
pub(crate) async fn capture_encoded(
    session: &Session,
    format: Format,
    timeout: Duration,
) -> Result<String, PageError> {
    #[derive(Deserialize)]
    struct Captured {
        data: String,
    }
    let params = match format {
        Format::Png => json!({ "format": "png" }),
        Format::Jpeg(quality) => json!({ "format": "jpeg", "quality": quality }),
    };
    let captured = tokio::time::timeout(
        timeout,
        session.call::<Captured>("Page.captureScreenshot", params),
    )
    .await
    .map_err(|_| {
        PageError::Other("The browser is not producing screenshot frames.".to_owned())
    })??;
    Ok(captured.data)
}

fn decode(data: &str) -> Result<Vec<u8>, PageError> {
    STANDARD
        .decode(data)
        .map_err(|error| PageError::Other(format!("the browser's picture is unreadable: {error}")))
}

pub(crate) async fn capture(
    page: &Page,
    session: &Session,
    still: Still,
) -> Result<Vec<u8>, PageError> {
    let deadline = Instant::now() + still.timeout;
    let encoded = capture_encoded(session, still.format, still.timeout).await?;
    let bytes = decode(&encoded)?;
    let Some(max) = still.max else {
        return Ok(bytes);
    };
    let Some(size) = jpeg_size(&bytes) else {
        return Ok(bytes);
    };
    if size.width <= max.width && size.height <= max.height {
        return Ok(bytes);
    }
    let scale = (f64::from(max.width) / f64::from(size.width))
        .min(f64::from(max.height) / f64::from(size.height));
    let smaller = size.scaled(scale);
    let budget = SHRINK_TIMEOUT.min(deadline.saturating_duration_since(Instant::now()));
    let shrunk = shrink(page, &encoded, still.format, smaller);
    match tokio::time::timeout(budget, shrunk).await {
        Ok(Ok(shrunk)) => decode(&shrunk),
        // The large one is as good.
        _ => Ok(bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_of_a_picture_is_in_its_header() {
        let mut picture = vec![
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xff, 0xc0, 0, 9, 8,
        ];
        picture.extend([0x06, 0x40, 0x0a, 0x00, 3, 0]);
        assert_eq!(
            jpeg_size(&picture),
            Some(Size {
                width: 2560,
                height: 1600
            })
        );
        for length in 0..picture.len() - 2 {
            assert_eq!(jpeg_size(&picture[..length]), None, "{length}");
        }
        assert_eq!(jpeg_size(b"\x89PNG"), None);
    }
}
