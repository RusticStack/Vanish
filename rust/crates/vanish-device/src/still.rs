//! Single pictures of a screen.

use std::ops::Range;

use bytes::Bytes;
use tokio::io::AsyncReadExt as _;
use vanish_contracts::{DeviceError, DeviceErrorReason as Reason};
use vanish_device_wire::Size;

use crate::adb::{self, AdbError};
use crate::emulator::{Control, Frame};
use crate::error::{failed, problem};
use crate::screen::Raw;
use crate::service::{Devices, Target};

const WHAT: &str = "take a screenshot";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
/// The longer side of the pictures agents get. Models make larger ones smaller themselves.
const LONGEST: u32 = 1200;

/// A picture for an agent. Positions in it are the ones the agent's tools take.
pub(crate) struct Shot {
    pub(crate) jpeg: Vec<u8>,
    pub(crate) size: Size,
}

/// The size an agent sees a screen in.
pub(crate) fn seen(screen: Size) -> Size {
    let longer = screen.width.max(screen.height).max(1);
    let scaled = |side: u32| {
        let side = u64::from(side) * u64::from(LONGEST) / u64::from(longer);
        u32::try_from(side).unwrap_or(LONGEST).max(1)
    };
    if longer <= LONGEST {
        screen
    } else {
        Size {
            width: scaled(screen.width),
            height: scaled(screen.height),
        }
    }
}

impl Devices {
    /// The screen as a PNG picture at its full size.
    pub async fn screenshot(&self, device: &str) -> Result<Bytes, DeviceError> {
        let target = self.ready(device).await?;
        if let Some(control) = self.control(&target).await
            && let Ok(png) = control.still().await
        {
            return Ok(png);
        }
        let taken = async {
            let stream = target.adb.open(&target.serial, "exec:screencap -p").await?;
            adb::rest(stream).await
        };
        let png = taken.await.map_err(|error| failed(WHAT, &error))?;
        if !png.starts_with(PNG) {
            return Err(refused(&png));
        }
        Ok(png.into())
    }

    async fn control(&self, target: &Target) -> Option<Control> {
        let endpoint = self.endpoint(target).await?;
        Control::connect(&endpoint)
            .await
            .inspect_err(|error| tracing::debug!(%error, "an emulator is reached over adb"))
            .ok()
    }

    /// The screen in the size agents see it.
    pub(crate) async fn shot(&self, target: &Target) -> Result<Shot, DeviceError> {
        let frame = match self.control(target).await {
            Some(control) => {
                let size = Size {
                    width: LONGEST,
                    height: LONGEST,
                };
                control.frame(size).await.ok()
            }
            None => None,
        };
        let frame = match frame {
            Some(frame) => frame,
            None => captured(target).await?,
        };
        let size = Size {
            width: frame.width,
            height: frame.height,
        };
        let jpeg = tokio::task::spawn_blocking(move || Raw::Rgb(frame).jpeg()).await;
        match jpeg {
            Ok(Ok(jpeg)) => Ok(Shot { jpeg, size }),
            _ => Err(problem(Reason::Failed, format!("Could not {WHAT}."))),
        }
    }
}

fn refused(said: &[u8]) -> DeviceError {
    let output = String::from_utf8_lossy(&said[..said.len().min(500)]).into_owned();
    failed(WHAT, &AdbError::Exit { code: 1, output })
}

/// A picture of any device, made smaller here: phones make a PNG in a second, this in half of one.
async fn captured(target: &Target) -> Result<Frame, DeviceError> {
    let taken = async {
        let mut stream = target.adb.open(&target.serial, "exec:screencap").await?;
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await?;
        Ok(bytes)
    };
    let bytes = taken
        .await
        .map_err(|error: AdbError| failed(WHAT, &error))?;
    let small = tokio::task::spawn_blocking(move || small(&bytes).ok_or(bytes));
    match small.await {
        Ok(Ok(frame)) => Ok(frame),
        Ok(Err(said)) => Err(refused(&said)),
        Err(_) => Err(problem(Reason::Failed, format!("Could not {WHAT}."))),
    }
}

/// Reads the width, the height, the format and, since Android 9, the color space before the pixels.
fn small(bytes: &[u8]) -> Option<Frame> {
    const RGBA: u32 = 1;
    let number = |at: usize| {
        let number = bytes.get(at * 4..at * 4 + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(number))
    };
    let (width, height) = (number(0)?, number(1)?);
    if number(2)? != RGBA || width == 0 || height == 0 {
        return None;
    }
    let length = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    let pixels = bytes.get(bytes.len().checked_sub(length)?..)?;
    let size = seen(Size { width, height });
    let row = width as usize * 4;
    let from = |at: u32, side: u32, all: u32| -> Range<usize> {
        let start = u64::from(at) * u64::from(all) / u64::from(side);
        let end = u64::from(at + 1) * u64::from(all) / u64::from(side);
        start as usize..end as usize
    };
    let mut small = Vec::with_capacity(size.width as usize * size.height as usize * 3);
    for y in 0..size.height {
        let rows = from(y, size.height, height);
        for x in 0..size.width {
            let columns = from(x, size.width, width);
            let mut sum = [0_u32; 3];
            for y in rows.clone() {
                let line = &pixels[y * row + columns.start * 4..y * row + columns.end * 4];
                for pixel in line.chunks_exact(4) {
                    for (sum, value) in sum.iter_mut().zip(pixel) {
                        *sum += u32::from(*value);
                    }
                }
            }
            let count = u32::try_from(rows.len() * columns.len()).ok()?.max(1);
            small.extend(sum.map(|sum| (sum / count) as u8));
        }
    }
    Some(Frame {
        width: size.width,
        height: size.height,
        turns: 0,
        pixels: small.into(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_averaged() {
        let mut bytes = Vec::new();
        for number in [4_u32, 2400, 1, 0] {
            bytes.extend(number.to_le_bytes());
        }
        for y in 0..2400_u32 {
            let light = if y % 2 == 0 { 100 } else { 200 };
            bytes.extend([light, 10, 20, 255].repeat(4));
        }
        let frame = small(&bytes).unwrap();
        assert_eq!((frame.width, frame.height), (2, 1200));
        assert_eq!(frame.pixels.len(), 2 * 1200 * 3);
        assert_eq!(frame.pixels[..3], [150, 10, 20]);
        assert!(small(b"screencap: not allowed").is_none());
        let size = |width, height| Size { width, height };
        assert_eq!(seen(size(1080, 2400)), size(540, 1200));
        assert_eq!(seen(size(320, 640)), size(320, 640));
    }
}
