//! The emulator's control interface, gRPC over HTTP/2 on this computer. Only what is used here of
//! `emulator_controller.proto`, which comes with every emulator. A generated client would need a
//! compiler for the file and bring a web server along.

use std::net::Ipv4Addr;
use std::time::Duration;

use bytes::{Buf as _, BufMut as _, Bytes, BytesMut};
use h2::RecvStream;
use h2::client::SendRequest;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, TE};
use prost::Message;
use tokio::net::TcpStream;
use tokio::task::AbortHandle;
use vanish_device_wire::Size;

use super::Endpoint;

const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// A picture of the largest screen, three bytes for each pixel, and some space.
const LARGEST: usize = 64 << 20;
const WINDOW: u32 = 16 << 20;
const PNG: i32 = 0;
const RGB: i32 = 2;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ControlError {
    #[error("the emulator's control interface does not answer: {0}")]
    Io(#[from] std::io::Error),
    #[error("the emulator's control interface ended the connection: {0}")]
    Http(#[from] h2::Error),
    #[error("the emulator answered something unexpected")]
    Protocol,
    #[error("the emulator refused with status {status}: {message}")]
    Refused { status: String, message: String },
    #[error("the emulator did not answer in time")]
    Late,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct Empty {}

#[derive(Clone, PartialEq, Message)]
struct Rotation {
    #[prost(int32, tag = "1")]
    rotation: i32,
}

#[derive(Clone, PartialEq, Message)]
struct ImageFormat {
    #[prost(int32, tag = "1")]
    format: i32,
    #[prost(message, optional, tag = "2")]
    rotation: Option<Rotation>,
    #[prost(uint32, tag = "3")]
    width: u32,
    #[prost(uint32, tag = "4")]
    height: u32,
}

#[derive(Clone, PartialEq, Message)]
struct Image {
    #[prost(message, optional, tag = "1")]
    format: Option<ImageFormat>,
    #[prost(bytes = "bytes", tag = "4")]
    image: Bytes,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct ClipData {
    #[prost(string, tag = "1")]
    pub(super) text: String,
}

/// What the screen shows, three bytes for each pixel.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Frame {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Quarter turns to the left, as the emulator is held.
    pub(crate) turns: u8,
    pub(crate) pixels: Bytes,
}

impl Frame {
    /// The picture for a screen that is turned so.
    pub(crate) fn turned(self, turns: u8) -> Self {
        let more = (turns + 4 - self.turns) % 4;
        if more == 0 {
            return self;
        }
        let (width, height) = (self.width as usize, self.height as usize);
        let (across, down) = if more == 2 {
            (width, height)
        } else {
            (height, width)
        };
        let mut pixels = BytesMut::with_capacity(self.pixels.len());
        for y in 0..down {
            for x in 0..across {
                let (from_x, from_y) = match more {
                    1 => (width - 1 - y, x),
                    2 => (width - 1 - x, height - 1 - y),
                    _ => (y, height - 1 - x),
                };
                let at = (from_y * width + from_x) * 3;
                pixels.extend_from_slice(&self.pixels[at..at + 3]);
            }
        }
        let (width, height) = if more == 2 {
            (self.width, self.height)
        } else {
            (self.height, self.width)
        };
        Self {
            width,
            height,
            turns,
            pixels: pixels.freeze(),
        }
    }
}

/// A connection to one emulator.
pub(crate) struct Control {
    requests: SendRequest<Bytes>,
    port: u16,
    authorization: Option<HeaderValue>,
    connection: AbortHandle,
}

impl Drop for Control {
    fn drop(&mut self) {
        self.connection.abort();
    }
}

fn framed(message: &impl Message) -> Bytes {
    let mut bytes = BytesMut::with_capacity(5 + message.encoded_len());
    bytes.put_u8(0);
    bytes.put_u32(u32::try_from(message.encoded_len()).unwrap_or(u32::MAX));
    // A buffer that grows takes every message.
    let _ = message.encode(&mut bytes);
    bytes.freeze()
}

fn check(headers: &HeaderMap) -> Result<(), ControlError> {
    let text = |name: &str| {
        headers
            .get(name)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
    };
    match text("grpc-status") {
        Some(status) if status != "0" => Err(ControlError::Refused {
            status,
            message: text("grpc-message").unwrap_or_default(),
        }),
        _ => Ok(()),
    }
}

impl Control {
    pub(crate) async fn connect(endpoint: &Endpoint) -> Result<Self, ControlError> {
        let opening = async {
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, endpoint.port)).await?;
            stream.set_nodelay(true)?;
            let (requests, connection) = h2::client::Builder::new()
                .initial_window_size(WINDOW)
                .initial_connection_window_size(2 * WINDOW)
                .max_frame_size(1 << 20)
                .handshake(stream)
                .await?;
            let connection = tokio::spawn(async move {
                if let Err(error) = connection.await {
                    tracing::debug!(%error, "an emulator's control interface closed");
                }
            })
            .abort_handle();
            let authorization = endpoint
                .token
                .as_ref()
                .map(|token| HeaderValue::from_str(&format!("Bearer {token}")))
                .transpose()
                .map_err(|_| ControlError::Protocol)?
                .map(|mut value| {
                    value.set_sensitive(true);
                    value
                });
            Ok(Self {
                requests,
                port: endpoint.port,
                authorization,
                connection,
            })
        };
        within(opening).await
    }

    async fn ask(&self, method: &str, message: &impl Message) -> Result<Messages, ControlError> {
        let mut request = http::Request::post(format!(
            "http://127.0.0.1:{}/android.emulation.control.EmulatorController/{method}",
            self.port
        ))
        .header(CONTENT_TYPE, "application/grpc")
        .header(TE, "trailers");
        if let Some(authorization) = &self.authorization {
            request = request.header(AUTHORIZATION, authorization);
        }
        let request = request.body(()).map_err(|_| ControlError::Protocol)?;
        let mut requests = self.requests.clone().ready().await?;
        let (response, mut sending) = requests.send_request(request, false)?;
        sending.send_data(framed(message), true)?;
        let response = response.await?;
        check(response.headers())?;
        Ok(Messages {
            body: response.into_body(),
            read: BytesMut::new(),
        })
    }

    pub(super) async fn call<A: Message + Default>(
        &self,
        method: &str,
        message: &impl Message,
    ) -> Result<A, ControlError> {
        within(async {
            let mut answer = self.ask(method, message).await?;
            let bytes = answer.next().await?.ok_or(ControlError::Protocol)?;
            A::decode(bytes).map_err(|_| ControlError::Protocol)
        })
        .await
    }

    /// The screen at its full size as a PNG picture, and how it is turned.
    pub(crate) async fn still(&self) -> Result<(Bytes, u8), ControlError> {
        let format = ImageFormat {
            format: PNG,
            ..ImageFormat::default()
        };
        let image: Image = self.call("getScreenshot", &format).await?;
        if image.image.is_empty() {
            return Err(ControlError::Protocol);
        }
        let turns = image.format.as_ref().map_or(0, turns);
        Ok((image.image, turns))
    }

    /// The screen now, never larger than `size`.
    pub(crate) async fn frame(&self, size: Size) -> Result<Frame, ControlError> {
        let format = ImageFormat {
            format: RGB,
            width: size.width,
            height: size.height,
            ..ImageFormat::default()
        };
        frame(self.call("getScreenshot", &format).await?).ok_or(ControlError::Protocol)
    }

    /// The screen's size in pixels while it is upright.
    pub(super) async fn natural_size(&self) -> Result<(u32, u32), ControlError> {
        // Only a picture that is not made smaller tells the pixels.
        let whole = Size {
            width: 0,
            height: 0,
        };
        let frame = self.frame(whole).await?;
        Ok(if frame.turns % 2 == 0 {
            (frame.width, frame.height)
        } else {
            (frame.height, frame.width)
        })
    }

    /// The screen now and after each change, never larger than `size`.
    pub(crate) async fn pictures(&self, size: Size) -> Result<Pictures, ControlError> {
        let format = ImageFormat {
            format: RGB,
            width: size.width,
            height: size.height,
            ..ImageFormat::default()
        };
        let messages = within(self.ask("streamScreenshot", &format)).await?;
        Ok(Pictures(messages))
    }
}

pub(crate) struct Pictures(Messages);

impl Pictures {
    /// The next picture. The screen may stand still for hours.
    pub(crate) async fn next(&mut self) -> Result<Frame, ControlError> {
        loop {
            let bytes = self.0.next().await?.ok_or(ControlError::Protocol)?;
            let image = Image::decode(bytes).map_err(|_| ControlError::Protocol)?;
            // It has no size while the screen is off.
            if let Some(frame) = frame(image) {
                return Ok(frame);
            }
        }
    }
}

fn turns(format: &ImageFormat) -> u8 {
    let rotation = format.rotation.as_ref();
    rotation.map_or(0, |rotation| (rotation.rotation & 3) as u8)
}

fn frame(image: Image) -> Option<Frame> {
    let format = image.format?;
    let bytes = format.width as usize * format.height as usize * 3;
    if bytes == 0 || image.image.len() < bytes {
        return None;
    }
    Some(Frame {
        width: format.width,
        height: format.height,
        turns: turns(&format),
        pixels: image.image.slice(..bytes),
    })
}

struct Messages {
    body: RecvStream,
    read: BytesMut,
}

impl Messages {
    async fn next(&mut self) -> Result<Option<Bytes>, ControlError> {
        loop {
            if let Some(length) = self.read.get(1..5) {
                let length = length
                    .try_into()
                    .map_or(usize::MAX, |length| u32::from_be_bytes(length) as usize);
                if length > LARGEST {
                    return Err(ControlError::Protocol);
                }
                if self.read.len() >= length + 5 {
                    self.read.advance(5);
                    return Ok(Some(self.read.split_to(length).freeze()));
                }
                self.read.reserve(length + 5 - self.read.len());
            }
            match self.body.data().await {
                Some(chunk) => {
                    let chunk = chunk?;
                    self.body.flow_control().release_capacity(chunk.len())?;
                    self.read.extend_from_slice(&chunk);
                }
                None => {
                    if let Some(trailers) = self.body.trailers().await? {
                        check(&trailers)?;
                    }
                    return Ok(None);
                }
            }
        }
    }
}

async fn within<T>(work: impl Future<Output = Result<T, ControlError>>) -> Result<T, ControlError> {
    tokio::time::timeout(ANSWER_WITHIN, work)
        .await
        .map_err(|_| ControlError::Late)?
}
