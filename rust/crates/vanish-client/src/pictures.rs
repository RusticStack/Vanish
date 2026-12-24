//! The pictures of a page or a device, decoded away from the threads that must not wait.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use tokio::task::JoinHandle;
use vanish_preview_wire::stream::{MAX_FRAME_HEIGHT, MAX_FRAME_WIDTH};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// Buffers kept for the next pictures: one shown, one waiting, one being filled.
const SPARE: usize = 3;

/// What the pictures of one view share: the pixels of old ones, used again because at 30 pictures
/// a second fresh memory for each costs more than decoding them, and how many there were.
#[derive(Debug, Default)]
pub(crate) struct Pool {
    spare: Mutex<Vec<Vec<u8>>>,
    pictures: AtomicU64,
}

/// A picture, 4 bytes a pixel: red, green, blue, opaque.
#[derive(Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Counts the pictures of this view.
    pub number: u64,
    pixels: Vec<u8>,
    pool: Arc<Pool>,
}

impl Picture {
    /// Reads a JPEG picture.
    #[must_use]
    pub fn read(jpeg: &[u8]) -> Option<Self> {
        decode(jpeg, &Arc::default())
    }
}

impl AsRef<[u8]> for Picture {
    fn as_ref(&self) -> &[u8] {
        &self.pixels
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        let mut spare = self.pool.spare.lock();
        if spare.len() < SPARE {
            spare.push(std::mem::take(&mut self.pixels));
        }
    }
}

/// `None` for something that is no picture; the next one is whole again.
fn decode(jpeg: &[u8], pool: &Arc<Pool>) -> Option<Picture> {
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
    let mut pixels = pool.spare.lock().pop().unwrap_or_default();
    pixels.resize(size, 0);
    // A picture that ends early keeps what is above.
    decoder.decode_into(&mut pixels).ok()?;
    Some(Picture {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        number: pool.pictures.fetch_add(1, Ordering::Relaxed) + 1,
        pixels,
        pool: pool.clone(),
    })
}

/// Decodes one picture after the other.
pub(crate) struct Decoder {
    pool: Arc<Pool>,
    running: Option<JoinHandle<Option<Picture>>>,
    /// The picture after the one that is decoded; an older one is not worth it.
    waiting: Option<Vec<u8>>,
}

impl Decoder {
    pub fn new(pool: Arc<Pool>) -> Self {
        Self {
            pool,
            running: None,
            waiting: None,
        }
    }

    /// Takes a picture that came. True when one that waited gave way to it.
    pub fn take(&mut self, jpeg: Vec<u8>) -> bool {
        if self.running.is_some() {
            return self.waiting.replace(jpeg).is_some();
        }
        self.start(jpeg);
        false
    }

    fn start(&mut self, jpeg: Vec<u8>) {
        let pool = self.pool.clone();
        self.running = Some(tokio::task::spawn_blocking(move || decode(&jpeg, &pool)));
    }

    /// The next picture. It waits for as long as none came, and may be given up at any time.
    pub async fn next(&mut self) -> Option<Picture> {
        let Some(running) = &mut self.running else {
            return std::future::pending().await;
        };
        // It fails only when the client ends.
        let picture = running.await.unwrap_or_default();
        self.running = None;
        if let Some(jpeg) = self.waiting.take() {
            self.start(jpeg);
        }
        picture
    }
}
