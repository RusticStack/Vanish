//! The screen and the input of a phone, over scrcpy's server: a small program that runs on the
//! device for as long as somebody looks. Android's own `screenrecord` has the same picture, but
//! ends after three minutes and when the device turns, and `input` starts a program for each touch.
//!
//! `scrcpy-server-v5.2` is the file of <https://github.com/Genymobile/scrcpy/releases/tag/v5.2>
//! (Apache-2.0, see LICENSE), unchanged. The protocol belongs to its version.

mod input;

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio::task::JoinSet;

use crate::adb::{Adb, AdbError, Packet};

pub(crate) use input::{button_code, key_code, messages};

const SERVER: &[u8] = include_bytes!("scrcpy-server-v5.2");
const VERSION: &str = "5.2";
/// Its name changes with its version, so that an older one is never started by mistake.
const PATH: &str = "/data/local/tmp/vanish-scrcpy-5.2.jar";
const START_WITHIN: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(50);
const FRAMES_PER_SECOND: u32 = 30;
/// Enough for text at the size of a panel.
const BIT_RATE: u32 = 6_000_000;
const LARGEST_PACKET: usize = 8 << 20;

const CONFIG: u8 = 0x40;
const SESSION: u8 = 0x80;

/// scrcpy's server on one device. It ends when this is dropped.
pub(crate) struct Session {
    video: BufReader<TcpStream>,
    control: TcpStream,
    /// The parameters of the stream, which go ahead of the next picture.
    config: Vec<u8>,
    /// Reads what the server says; without a reader it would stop.
    _running: JoinSet<()>,
}

pub(crate) enum Unit {
    /// The size of the pictures from here on.
    Size { width: u16, height: u16 },
    /// One coded picture. Every one is needed: the next are built on it.
    Picture(Vec<u8>),
}

impl Session {
    /// Starts it with pictures whose longer side has at most `longest` pixels.
    pub(crate) async fn start(adb: &Adb, serial: &str, longest: u32) -> Result<Self, AdbError> {
        tokio::time::timeout(START_WITHIN, Self::starting(adb, serial, longest))
            .await
            .map_err(|_| AdbError::Late)?
    }

    async fn starting(adb: &Adb, serial: &str, longest: u32) -> Result<Self, AdbError> {
        let there = adb
            .run(serial, &format!("stat -c %s {PATH}"))
            .await?
            .text()
            .trim()
            .parse::<usize>();
        if there != Ok(SERVER.len()) {
            adb.push(serial, SERVER, PATH).await?;
        }
        let id = random_id();
        let mut shell = adb
            .shell(
                serial,
                &format!(
                    "CLASSPATH={PATH} exec app_process / com.genymobile.scrcpy.Server {VERSION} \
                     scid={id:08x} log_level=warn audio=false control=true tunnel_forward=true \
                     cleanup=false send_device_meta=false clipboard_autosync=false \
                     max_size={longest} max_fps={FRAMES_PER_SECOND} video_bit_rate={BIT_RATE}"
                ),
            )
            .await?;
        let (said, ended) = (
            std::sync::Arc::new(std::sync::Mutex::new(String::new())),
            std::sync::Arc::new(Notify::new()),
        );
        let mut running = JoinSet::new();
        running.spawn({
            let (said, ended) = (said.clone(), ended.clone());
            async move {
                while let Ok(Some(packet)) = shell.next().await {
                    let (Packet::Out(text) | Packet::Error(text)) = packet else {
                        break;
                    };
                    let text = String::from_utf8_lossy(&text);
                    tracing::debug!(text = text.trim(), "scrcpy's server");
                    let mut said = said
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if said.len() < 4096 {
                        said.push_str(&text);
                    }
                }
                ended.notify_one();
            }
        });
        let name = format!("localabstract:scrcpy_{id:08x}");
        let sockets = async {
            let mut video = loop {
                if let Some(video) = first(adb, serial, &name).await {
                    break video;
                }
                // There is no sign of a program that begins to listen.
                tokio::time::sleep(LOOK_EVERY).await;
            };
            let control = adb.open(serial, &name).await?;
            let mut codec = [0; 4];
            video.read_exact(&mut codec).await?;
            if codec != *b"h264" {
                return Err(AdbError::Protocol);
            }
            Ok((video, control))
        };
        let (video, control) = tokio::select! {
            sockets = sockets => sockets?,
            () = ended.notified() => {
                let output = said.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                return Err(AdbError::Exit { code: 1, output });
            }
        };
        Ok(Self {
            video: BufReader::with_capacity(64 << 10, video),
            control,
            config: Vec::new(),
            _running: running,
        })
    }

    /// Its two halves: what it shows, and what it is told.
    pub(crate) fn split(self) -> (Video, TcpStream) {
        (
            Video {
                stream: self.video,
                config: self.config,
                _running: self._running,
            },
            self.control,
        )
    }
}

/// The first connection, which gets one byte once the server has it. adb accepts connections to a
/// name nobody listens to and closes them.
async fn first(adb: &Adb, serial: &str, name: &str) -> Option<TcpStream> {
    let mut stream = adb.open(serial, name).await.ok()?;
    stream.read_u8().await.ok()?;
    Some(stream)
}

/// 31 bits, as the server wants them.
fn random_id() -> u32 {
    use std::hash::{BuildHasher as _, RandomState};
    (RandomState::new().hash_one(std::process::id()) >> 33) as u32
}

pub(crate) struct Video<S = TcpStream> {
    stream: BufReader<S>,
    config: Vec<u8>,
    _running: JoinSet<()>,
}

impl<S: AsyncRead + Unpin> Video<S> {
    pub(crate) async fn next(&mut self) -> Result<Unit, AdbError> {
        loop {
            let mut head = [0; 12];
            self.stream.read_exact(&mut head).await?;
            let [flags, .., a, b, c, d] = head;
            let last = u32::from_be_bytes([a, b, c, d]);
            if flags & SESSION != 0 {
                let [_, _, _, _, a, b, c, d, ..] = head;
                let side = |length: u32| u16::try_from(length).map_err(|_| AdbError::Protocol);
                return Ok(Unit::Size {
                    width: side(u32::from_be_bytes([a, b, c, d]))?,
                    height: side(last)?,
                });
            }
            let length = last as usize;
            if length > LARGEST_PACKET {
                return Err(AdbError::Protocol);
            }
            let mut unit = std::mem::take(&mut self.config);
            let before = unit.len();
            unit.resize(before + length, 0);
            self.stream.read_exact(&mut unit[before..]).await?;
            if flags & CONFIG == 0 {
                return Ok(Unit::Picture(unit));
            }
            self.config = unit;
        }
    }
}

pub(crate) async fn write(control: &mut TcpStream, message: &[u8]) -> Result<(), AdbError> {
    tokio::time::timeout(Duration::from_secs(5), control.write_all(message))
        .await
        .map_err(|_| AdbError::Late)??;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// What scrcpy publishes beside the file.
    const PUBLISHED: &str = "24c077cb675b72adfa759e9d46a561585201a999fba172e196de85c71aae7e56";

    #[test]
    fn the_server_is_the_published_one() {
        use sha2::{Digest as _, Sha256};
        let hash: String = Sha256::digest(SERVER)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hash, PUBLISHED);
    }

    #[tokio::test]
    async fn units_carry_the_parameters_before_them() {
        let mut bytes = vec![SESSION, 0, 0, 0, 0, 0, 2, 28, 0, 0, 4, 176];
        let packet = |flags: u8, content: &[u8]| {
            let mut packet = vec![flags, 0, 0, 0, 0, 0, 0, 9];
            packet.extend(u32::try_from(content.len()).unwrap().to_be_bytes());
            packet.extend(content);
            packet
        };
        bytes.extend(packet(CONFIG, b"sps"));
        bytes.extend(packet(0x20, b"key"));
        bytes.extend(packet(0, b"next"));
        let mut video = Video {
            stream: BufReader::new(&bytes[..]),
            config: Vec::new(),
            _running: JoinSet::new(),
        };
        assert!(matches!(
            video.next().await.unwrap(),
            Unit::Size {
                width: 540,
                height: 1200
            }
        ));
        for expected in [&b"spskey"[..], b"next"] {
            let Unit::Picture(unit) = video.next().await.unwrap() else {
                panic!("a picture");
            };
            assert_eq!(unit, expected);
        }
        assert!(video.next().await.is_err(), "the stream ended");
    }
}
