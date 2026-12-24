//! Pictures the app cannot draw itself, made into ones it can.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

/// The longest side that is drawn.
const MOST_SIDE: u32 = 16_384;
/// Memory for one picture: 32 megapixels of eight bytes.
const MOST_MEMORY: u64 = 256 * 1024 * 1024;

/// What an image is by its bytes, when the clipboard takes it.
#[must_use]
pub fn clipboard_kind(bytes: &[u8]) -> Option<&'static str> {
    use ImageFormat::{Gif, Jpeg, Png, WebP};
    let format = image::guess_format(bytes).ok()?;
    matches!(format, Png | Jpeg | Gif | WebP).then(|| format.to_mime_type())
}

/// A TIFF as PNG, turned the way it says. The error is the text for the user.
pub fn from_tiff(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let read = || {
        let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Tiff);
        let mut limits = Limits::default();
        limits.max_image_width = Some(MOST_SIDE);
        limits.max_image_height = Some(MOST_SIDE);
        limits.max_alloc = Some(MOST_MEMORY);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let turned = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(turned);
        let mut png = Cursor::new(Vec::new());
        // PNG knows no floating point.
        let image = match image {
            DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_) => {
                DynamicImage::ImageRgba8(image.to_rgba8())
            }
            other => other,
        };
        image.write_to(&mut png, ImageFormat::Png)?;
        Ok(png.into_inner())
    };
    read().map_err(|error: image::ImageError| format!("This TIFF cannot be shown: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tiff_becomes_a_png() {
        let mut tiff = Cursor::new(Vec::new());
        let image =
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(3, 2, image::Rgb([1, 2, 3])));
        image.write_to(&mut tiff, ImageFormat::Tiff).unwrap();
        let png = image::load_from_memory(&from_tiff(tiff.get_ref()).unwrap()).unwrap();
        assert_eq!((png.width(), png.height()), (3, 2));
        assert_eq!(png.to_rgb8(), image.to_rgb8());
        assert!(from_tiff(b"II*\0").is_err());
    }
}
