//! The size an image is shown at, from its header.

/// Whether a JPEG's EXIF orientation turns it on its side.
fn rotated(bytes: &[u8]) -> bool {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return false;
    }
    let mut at = 2;
    while let Some(&[0xff, marker, high, low]) = bytes.get(at..at + 4) {
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        let length = usize::from(u16::from_be_bytes([high, low]));
        if marker == 0xe1
            && bytes.get(at + 4..at + 8) == Some(b"Exif")
            && let Some(tiff) = bytes.get(at + 10..(at + 2 + length).min(bytes.len()))
        {
            return tiff_rotated(tiff).unwrap_or(false);
        }
        at += 2 + length.max(2);
    }
    false
}

fn tiff_rotated(tiff: &[u8]) -> Option<bool> {
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |at: usize| {
        let bytes: [u8; 2] = tiff.get(at..at + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let bytes: [u8; 4] = tiff.get(4..8)?.try_into().ok()?;
    let directory = usize::try_from(if little {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    })
    .ok()?;
    for entry in 0..usize::from(u16_at(directory)?) {
        let at = directory + 2 + entry * 12;
        if u16_at(at)? == 0x0112 {
            return Some((5..=8).contains(&u16_at(at + 8)?));
        }
    }
    Some(false)
}

/// Width and height of a PNG, JPEG, GIF or WebP, from its first bytes.
pub(crate) fn image_dimensions(header: &[u8]) -> Option<(usize, usize)> {
    let size = imagesize::blob_size(header).ok()?;
    Some(if rotated(header) {
        (size.height, size.width)
    } else {
        (size.width, size.height)
    })
}
