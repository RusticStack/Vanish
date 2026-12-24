//! Pictures made small enough for a message, the way the web app does it.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};

/// The largest picture a message takes.
pub(crate) const MAX_PICTURE: usize = 10 * 1024 * 1024;
/// More than this is not worth reading to make it smaller.
pub(crate) const MAX_SOURCE: u64 = 50 * 1024 * 1024;
/// The models scale down whatever is larger.
const LONGEST_EDGE: u32 = 2_000;
/// A small file can claim to be a huge picture.
const MAX_MEMORY: u64 = 512 * 1024 * 1024;
const QUALITIES: [u8; 4] = [92, 85, 78, 68];
const SCALES: [f64; 3] = [1.0, 0.75, 0.55];

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PictureError {
    #[error("it could not be read as an image")]
    Unreadable,
    #[error("it is too large to attach, even after compression")]
    TooLarge,
}

/// The kinds of pictures the models read.
pub(crate) fn kind(start: &[u8]) -> Option<ImageFormat> {
    image::guess_format(start).ok().filter(|format| {
        matches!(
            format,
            ImageFormat::Gif | ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
        )
    })
}

pub(crate) fn extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Gif => "gif",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        _ => "png",
    }
}

fn decode(bytes: &[u8], format: ImageFormat) -> Option<DynamicImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    Some(picture)
}

fn is_transparent(picture: &DynamicImage) -> bool {
    picture.color().has_alpha() && picture.to_rgba8().pixels().any(|pixel| pixel.0[3] < 255)
}

fn on_white(picture: &DynamicImage) -> DynamicImage {
    let pixels = picture.to_rgba8();
    let mut white = RgbaImage::from_pixel(pixels.width(), pixels.height(), Rgba([255; 4]));
    image::imageops::overlay(&mut white, &pixels, 0, 0);
    DynamicImage::ImageRgba8(white)
}

fn jpeg(picture: &DynamicImage, quality: u8) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut bytes, quality);
    picture.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(bytes)
}

fn scaled(picture: &DynamicImage, scale: f64) -> DynamicImage {
    let longest = f64::from(picture.width().max(picture.height()));
    let edge = (longest.min(f64::from(LONGEST_EDGE)) * scale)
        .round()
        .max(1.0);
    if edge >= longest {
        return picture.clone();
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "between 1 and LONGEST_EDGE"
    )]
    let edge = edge as u32;
    picture.resize(edge, edge, FilterType::CatmullRom)
}

/// The picture as it is sent, or `None` when it can go as it is. Without `resize` that is any one
/// that a message can take.
pub(crate) fn fit(
    bytes: &[u8],
    format: ImageFormat,
    resize: bool,
) -> Result<Option<(Vec<u8>, ImageFormat)>, PictureError> {
    let picture = decode(bytes, format).ok_or(PictureError::Unreadable)?;
    let small = bytes.len() <= MAX_PICTURE;
    // Scaling would stop an animation.
    let fits = !resize
        || picture.width().max(picture.height()) <= LONGEST_EDGE
        || format == ImageFormat::Gif;
    if small && fits {
        return Ok(None);
    }
    if is_transparent(&picture) {
        for scale in SCALES {
            let mut bytes = Cursor::new(Vec::new());
            let written = scaled(&picture, scale).write_to(&mut bytes, ImageFormat::Png);
            if written.is_ok() && bytes.get_ref().len() <= MAX_PICTURE {
                return Ok(Some((bytes.into_inner(), ImageFormat::Png)));
            }
        }
    }
    let opaque = if picture.color().has_alpha() {
        on_white(&picture)
    } else {
        picture
    };
    for scale in SCALES {
        let picture = scaled(&opaque, scale);
        for quality in QUALITIES {
            match jpeg(&picture, quality) {
                Some(bytes) if bytes.len() <= MAX_PICTURE => {
                    return Ok(Some((bytes, ImageFormat::Jpeg)));
                }
                _ => {}
            }
        }
    }
    Err(PictureError::TooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(picture: DynamicImage) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        picture.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_large_picture_is_scaled_and_keeps_its_transparency() {
        let opaque = png(DynamicImage::new_rgb8(3_000, 1_500));
        assert_eq!(kind(&opaque), Some(ImageFormat::Png));
        let (bytes, format) = fit(&opaque, ImageFormat::Png, true).unwrap().unwrap();
        assert_eq!(fit(&opaque, ImageFormat::Png, false), Ok(None));
        assert_eq!(format, ImageFormat::Jpeg);
        let sent = decode(&bytes, format).unwrap();
        assert_eq!((sent.width(), sent.height()), (2_000, 1_000));

        let clear = png(DynamicImage::new_rgba8(2_500, 10));
        let (_, format) = fit(&clear, ImageFormat::Png, true).unwrap().unwrap();
        assert_eq!(format, ImageFormat::Png);
    }

    #[test]
    fn a_small_picture_stays_and_a_broken_one_is_told() {
        let small = png(DynamicImage::new_rgb8(20, 10));
        assert_eq!(fit(&small, ImageFormat::Png, true), Ok(None));
        assert_eq!(
            fit(&small[..small.len() / 2], ImageFormat::Png, true),
            Err(PictureError::Unreadable)
        );
        assert_eq!(kind(b"%PDF-1.7"), None);
    }
}
