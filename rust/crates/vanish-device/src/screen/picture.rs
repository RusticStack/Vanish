//! Makes the JPEG pictures viewers get.

use std::sync::Arc;

use jpeg_encoder::{ColorType, Encoder, EncodingError, ImageBuffer, JpegColorType, SamplingFactor};
use rusty_h264_common::YuvFrame;

use crate::emulator::Frame;

/// Letters stay sharp; 90 would take half as much again.
const QUALITY: u8 = 80;

/// What a screen shows, as its source has it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Raw {
    /// With how Android has turned the screen.
    Rgb(Frame, u8),
    Yuv(Arc<YuvFrame>),
}

impl Raw {
    pub(crate) fn jpeg(&self) -> Result<Vec<u8>, EncodingError> {
        let mut jpeg = Vec::with_capacity(96 << 10);
        let mut encoder = Encoder::new(&mut jpeg, QUALITY);
        encoder.set_sampling_factor(SamplingFactor::R_4_2_0);
        let side = |length: usize| u16::try_from(length).unwrap_or(u16::MAX);
        match self {
            Self::Rgb(frame, turns) => {
                let frame = frame.clone().turned(*turns);
                encoder.encode(
                    &frame.pixels,
                    side(frame.width as usize),
                    side(frame.height as usize),
                    ColorType::Rgb,
                )?;
            }
            Self::Yuv(frame) => encoder.encode_image(Planes(frame))?,
        }
        Ok(jpeg)
    }
}

/// Video has its colors as JPEG does, in a smaller range.
struct Planes<'a>(&'a YuvFrame);

/// Black is 16 and white 235 in video, 0 and 255 in JPEG.
const LUMA: [u8; 256] = range(16, 219, 0);
/// The colors go from 16 to 240 around 128.
const CHROMA: [u8; 256] = range(128, 224, 128);

const fn range(from: i32, span: i32, to: i32) -> [u8; 256] {
    let mut table = [0; 256];
    let mut at = 0;
    while at < 256 {
        let scaled = (at as i32 - from) * 255;
        let half = if scaled < 0 { -span / 2 } else { span / 2 };
        let value = (scaled + half) / span + to;
        table[at] = if value < 0 {
            0
        } else if value > 255 {
            255
        } else {
            value as u8
        };
        at += 1;
    }
    table
}

impl ImageBuffer for Planes<'_> {
    fn get_jpeg_color_type(&self) -> JpegColorType {
        JpegColorType::Ycbcr
    }

    fn width(&self) -> u16 {
        u16::try_from(self.0.width).unwrap_or(u16::MAX)
    }

    fn height(&self) -> u16 {
        u16::try_from(self.0.height).unwrap_or(u16::MAX)
    }

    fn fill_buffers(&self, y: u16, buffers: &mut [Vec<u8>; 4]) {
        let frame = self.0;
        let y = usize::from(y);
        let width = frame.width;
        let [luma, blue, red, _] = buffers;
        match frame.y.get(y * width..(y + 1) * width) {
            Some(row) => {
                luma.reserve(row.len());
                luma.extend(row.iter().map(|&value| LUMA[usize::from(value)]));
            }
            None => luma.extend(std::iter::repeat_n(LUMA[128], width)),
        }
        let half = width / 2;
        let row_y = y / 2;
        for (plane, buffer) in [(&frame.u, blue), (&frame.v, red)] {
            match plane.get(row_y * half..(row_y + 1) * half) {
                Some(row) => {
                    buffer.reserve(row.len() * 2);
                    for &value in row {
                        let c = CHROMA[usize::from(value)];
                        buffer.push(c);
                        buffer.push(c);
                    }
                }
                None => buffer.extend(std::iter::repeat_n(CHROMA[128], half * 2)),
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn video_colors_fill_the_range_of_a_picture() {
        assert_eq!(
            [LUMA[0], LUMA[16], LUMA[126], LUMA[235], LUMA[255]],
            [0, 0, 128, 255, 255]
        );
        assert_eq!([CHROMA[16], CHROMA[128], CHROMA[240]], [0, 128, 255]);
    }

    #[test]
    fn both_kinds_become_pictures() {
        let gray = Raw::Yuv(Arc::new(YuvFrame {
            width: 32,
            height: 16,
            y: vec![126; 32 * 16],
            u: vec![128; 16 * 8],
            v: vec![128; 16 * 8],
        }));
        let red = Frame {
            width: 32,
            height: 16,
            turns: 0,
            pixels: [200, 0, 0].repeat(32 * 16).into(),
        };
        let red = Raw::Rgb(red, 0);
        for (raw, expected) in [(gray, [128, 128, 128]), (red, [200, 0, 0])] {
            let jpeg = raw.jpeg().unwrap();
            let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(&jpeg));
            let pixels = decoder.decode().unwrap();
            assert_eq!(decoder.dimensions(), Some((32, 16)));
            let near = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 3;
            assert!(
                pixels
                    .chunks(3)
                    .all(|pixel| pixel.iter().zip(&expected).all(near))
            );
        }
    }
}
