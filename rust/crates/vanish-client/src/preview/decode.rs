//! The pictures of a page, away from the threads that must not wait.

use std::sync::Arc;

use parking_lot::Mutex;
use vanish_preview_wire::stream::{MAX_FRAME_HEIGHT, MAX_FRAME_WIDTH};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// Buffers kept for the next pictures: one shown, one waiting, one being filled.
const SPARE: usize = 3;

/// The pixels of old pictures, used again: at 30 pictures a second fresh memory for each costs
/// more than decoding them.
#[derive(Debug, Default)]
pub(super) struct Pool(Mutex<Vec<Vec<u8>>>);

/// A picture of the page, 4 bytes a pixel: red, green, blue, opaque.
#[derive(Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Counts the pictures of this tab.
    pub number: u64,
    pixels: Vec<u8>,
    pool: Arc<Pool>,
}

impl Picture {
    /// Reads a JPEG picture.
    #[must_use]
    pub fn read(jpeg: &[u8]) -> Option<Self> {
        decode(jpeg, 0, &Arc::default())
    }
}

impl AsRef<[u8]> for Picture {
    fn as_ref(&self) -> &[u8] {
        &self.pixels
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        let mut spare = self.pool.0.lock();
        if spare.len() < SPARE {
            spare.push(std::mem::take(&mut self.pixels));
        }
    }
}

/// `None` for something that is no picture; the next one shows the page again.
pub(super) fn decode(jpeg: &[u8], number: u64, pool: &Arc<Pool>) -> Option<Picture> {
    let options = DecoderOptions::default()
        .set_max_width(MAX_FRAME_WIDTH as usize)
        .set_max_height(MAX_FRAME_HEIGHT as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    decoder.decode_headers().ok()?;
    let (width, height) = decoder.output_dimensions()?;
    let size = decoder.output_buffer_size()?;
    if size == 0 || size != width * height * 4 {
        return None;
    }
    let mut pixels = pool.0.lock().pop().unwrap_or_default();
    pixels.resize(size, 0);
    // A picture that ends early keeps what is above.
    decoder.decode_into(&mut pixels).ok()?;
    Some(Picture {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        number,
        pixels,
        pool: pool.clone(),
    })
}
