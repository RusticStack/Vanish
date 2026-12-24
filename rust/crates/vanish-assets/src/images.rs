//! Images found inside other data: a tool's output and a macOS icon file.

use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use serde_json::Value;
use vanish_contracts::AssetImageDimensions;

const MAX_IMAGES: usize = 8;
/// 10 MiB of image, as base64.
const MAX_BASE64: usize = (10 * 1024 * 1024_usize).div_ceil(3) * 4;
const HEADER_BYTES: usize = 256 * 1024;
/// As browsers and Node read it.
pub(crate) const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Image {
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// The type and data of an image block. Only raster types: an agent's SVG or HTML must not be
/// served as a document.
fn block_image(block: &Value) -> Option<(String, Option<&str>)> {
    if block.get("type")? != "image" {
        return None;
    }
    let source = block.get("source").filter(|source| source.is_object());
    let (mime_type, data) = match source {
        Some(source) if source.get("type")? == "base64" => {
            (source.get("media_type")?, source.get("data"))
        }
        Some(_) => return None,
        None => (block.get("mimeType")?, block.get("data")),
    };
    let mime_type = mime_type.as_str()?.to_ascii_lowercase();
    matches!(
        mime_type.as_str(),
        "image/gif" | "image/jpeg" | "image/png" | "image/webp"
    )
    .then(|| (mime_type, data.and_then(Value::as_str)))
}

/// The `index`th image of a tool's output, counted as the clients count them.
pub(crate) fn tool_output_image(output: &Value, index: usize) -> Option<Image> {
    let blocks = match output {
        Value::Array(blocks) => blocks.as_slice(),
        other => other
            .get("content")
            .and_then(Value::as_array)
            .map_or(std::slice::from_ref(other), Vec::as_slice),
    };
    let (mime_type, data) = blocks
        .iter()
        .filter_map(block_image)
        .take(MAX_IMAGES)
        .nth(index)?;
    let data = data.filter(|data| data.len() <= MAX_BASE64)?;
    Some(Image {
        mime_type,
        bytes: LENIENT.decode(data).ok()?,
    })
}

/// `None` also for an image with EXIF data: that may turn it on its side, and a client measures
/// an image it is told nothing about.
pub(crate) fn dimensions(bytes: &[u8]) -> Option<AssetImageDimensions> {
    let header = bytes.get(..HEADER_BYTES).unwrap_or(bytes);
    if header
        .windows(4)
        .any(|name| name == b"Exif" || name == b"eXIf")
    {
        return None;
    }
    let size = imagesize::blob_size(header).ok()?;
    Some(AssetImageDimensions {
        width: u64::try_from(size.width).ok().filter(|width| *width > 0)?,
        height: u64::try_from(size.height)
            .ok()
            .filter(|height| *height > 0)?,
    })
}

/// The smallest PNG of an `.icns` file at least `min` pixels wide, or else its largest.
pub(crate) fn icns_png(bytes: &[u8], min: usize) -> Option<Vec<u8>> {
    let long = |at: usize| -> Option<usize> {
        let bytes: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
        usize::try_from(u32::from_be_bytes(bytes)).ok()
    };
    if !bytes.starts_with(b"icns") {
        return None;
    }
    let end = long(4)?.min(bytes.len());
    let mut best: Option<(usize, &[u8])> = None;
    let mut at = 8;
    while at + 8 <= end {
        let length = long(at + 4)?;
        if length < 8 || length > end - at {
            break;
        }
        let entry = &bytes[at + 8..at + length];
        at += length;
        if !entry.starts_with(b"\x89PNG") {
            continue;
        }
        let Ok(size) = imagesize::blob_size(entry) else {
            continue;
        };
        let better = best.is_none_or(|(width, _)| {
            if width < min {
                size.width > width
            } else {
                size.width >= min && size.width < width
            }
        });
        if better {
            best = Some((size.width, entry));
        }
    }
    best.map(|(_, png)| png.to_vec())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn png(width: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        bytes
    }

    #[test]
    fn a_tool_image_is_counted_among_images_and_is_never_a_document() {
        let output = json!({"content": [
            {"type": "text", "text": "hi"},
            {"type": "image", "mimeType": "image/svg+xml", "data": "AAAA"},
            {"type": "image", "source": {"type": "url", "url": "https://example.com"}},
            {"type": "image", "source": {"type": "base64", "media_type": "image/PNG", "data": "AAAA"}},
            {"type": "image", "mimeType": "image/webp"},
        ]});
        let first = tool_output_image(&output, 0).expect("the PNG");
        assert_eq!(
            (first.mime_type.as_str(), first.bytes.len()),
            ("image/png", 3)
        );
        assert_eq!(tool_output_image(&output, 1), None);
        assert_eq!(tool_output_image(&output, 2), None);
        let bare = json!({"type": "image", "mimeType": "image/gif", "data": "AA=="});
        assert!(tool_output_image(&bare, 0).is_some());
    }

    #[test]
    fn an_icns_gives_its_smallest_large_enough_png_and_survives_damage() {
        let mut file = b"icns\0\0\0\0".to_vec();
        for width in [32, 256, 128, 512] {
            let png = png(width);
            file.extend(b"ic07");
            file.extend(u32::try_from(png.len() + 8).expect("small").to_be_bytes());
            file.extend(png);
        }
        let length = u32::try_from(file.len()).expect("small").to_be_bytes();
        file[4..8].copy_from_slice(&length);
        assert_eq!(icns_png(&file, 96), Some(png(128)));
        assert_eq!(icns_png(&file, 1000), Some(png(512)));
        for cut in 0..file.len() {
            let _ = icns_png(&file[..cut], 96);
        }
        let mut broken = file.clone();
        broken[12..16].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(icns_png(&broken, 96), None);
    }
}
