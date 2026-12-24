//! Where the pictures of a device come from, and where what viewers do goes to.

use std::sync::{Arc, Weak};

use rusty_h264_decoder::Decoder;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;
use vanish_contracts::DeviceError;
use vanish_device_wire::Size;

use super::picture::Raw;
use super::{LINGER, Order, Screen};
use crate::act::Act;
use crate::adb::AdbError;
use crate::emulator::{self, Control, ControlError};
use crate::error::{failed, problem, with_details};
use crate::scrcpy::{self, Session, Unit, Video};
use crate::service::{Devices, Target};

/// The sizes phones are asked for, by the longer side: another size starts the video again.
const VIDEO_SIZES: [u32; 5] = [800, 1200, 1600, 2000, 2800];

/// Why a source ended.
#[derive(Debug, thiserror::Error)]
enum Broken {
    #[error(transparent)]
    Adb(#[from] AdbError),
    #[error(transparent)]
    Control(#[from] ControlError),
    #[error("its video cannot be shown: {0}")]
    Video(String),
}

impl From<Broken> for DeviceError {
    fn from(broken: Broken) -> Self {
        const WHAT: &str = "show the screen";
        match broken {
            Broken::Adb(error) => failed(WHAT, &error),
            other => with_details(
                problem(
                    vanish_contracts::DeviceErrorReason::Failed,
                    format!("Could not {WHAT}."),
                ),
                &other.to_string(),
            ),
        }
    }
}

enum Hand {
    Emulator(Box<Control>, emulator::Input),
    Phone(tokio::net::TcpStream, watch::Receiver<(u16, u16)>),
}

struct Source {
    pictures: watch::Receiver<Option<Raw>>,
    /// Quarter turns of an emulator.
    turns: watch::Receiver<u8>,
    hand: Hand,
    /// Reads the pictures. It ends with this, or alone when it broke.
    reader: JoinSet<Broken>,
}

impl Source {
    async fn emulator(
        target: &Target,
        endpoint: &emulator::Endpoint,
        size: Size,
    ) -> Result<Self, Broken> {
        let control = Control::connect(endpoint).await?;
        let mut stream = control.pictures(size).await?;
        let input =
            emulator::Input::new(&control, target.adb.clone(), target.serial.clone()).await?;
        let (sender, pictures) = watch::channel(None);
        let (turn, turns) = watch::channel(0);
        let mut reader = JoinSet::new();
        reader.spawn(async move {
            loop {
                match stream.next().await {
                    Ok(frame) => {
                        turn.send_if_modified(|turns| {
                            let changed = *turns != frame.turns;
                            *turns = frame.turns;
                            changed
                        });
                        sender.send_replace(Some(Raw::Rgb(frame)));
                    }
                    Err(error) => return error.into(),
                }
            }
        });
        Ok(Self {
            pictures,
            turns,
            hand: Hand::Emulator(Box::new(control), input),
            reader,
        })
    }

    async fn phone(target: &Target, size: Size) -> Result<Self, Broken> {
        let longest = video_size(size);
        let (video, control) = Session::start(&target.adb, &target.serial, longest)
            .await?
            .split();
        let (sender, pictures) = watch::channel(None);
        let (sized, sizes) = watch::channel((0, 0));
        let mut reader = JoinSet::new();
        reader.spawn(decode(video, sender, sized));
        Ok(Self {
            pictures,
            turns: watch::channel(0).1,
            hand: Hand::Phone(control, sizes),
            reader,
        })
    }

    async fn act(&mut self, act: Act) -> Result<(), Broken> {
        match &mut self.hand {
            Hand::Emulator(control, input) => {
                input.turned(*self.turns.borrow());
                input.act(control, act).await?;
            }
            Hand::Phone(control, size) => {
                let size = *size.borrow();
                for message in scrcpy::messages(&act, size) {
                    scrcpy::write(control, &message).await?;
                }
            }
        }
        Ok(())
    }

    fn scrolling(&self) -> Option<Instant> {
        match &self.hand {
            Hand::Emulator(_, input) => input.scrolling(),
            Hand::Phone(..) => None,
        }
    }

    async fn scroll_on(&mut self) -> Result<(), Broken> {
        if let Hand::Emulator(control, input) = &mut self.hand {
            input.scroll_on(control).await?;
        }
        Ok(())
    }
}

fn video_size(size: Size) -> u32 {
    let longer = size.width.max(size.height);
    VIDEO_SIZES
        .into_iter()
        .find(|size| *size >= longer)
        .unwrap_or(2800)
}

/// Every picture of a video is needed to read the next one, also when nobody takes it.
async fn decode(
    mut video: Video,
    pictures: watch::Sender<Option<Raw>>,
    sizes: watch::Sender<(u16, u16)>,
) -> Broken {
    let mut decoder = Decoder::new();
    let mut wrong = 0;
    loop {
        let unit = match video.next().await {
            Ok(Unit::Picture(unit)) => unit,
            Ok(Unit::Size { width, height }) => {
                sizes.send_replace((width, height));
                continue;
            }
            Err(error) => return error.into(),
        };
        let decoded = tokio::task::spawn_blocking(move || {
            let decoded = decoder.decode(&unit);
            (decoder, decoded)
        })
        .await;
        let decoded = match decoded {
            Ok((kept, decoded)) => {
                decoder = kept;
                decoded
            }
            Err(error) => return Broken::Video(error.to_string()),
        };
        match decoded {
            Ok(Some(frame)) => {
                wrong = 0;
                pictures.send_replace(Some(Raw::Yuv(Arc::new(frame))));
            }
            Ok(None) => {}
            // A few may be damaged; a kind of video nobody can read never gets better.
            Err(error) => {
                wrong += 1;
                if wrong > 30 {
                    return Broken::Video(error.to_string());
                }
            }
        }
    }
}

/// Makes a picture whenever there is a new one and a viewer can take it.
async fn encode(screen: Weak<Screen>, mut pictures: watch::Receiver<Option<Raw>>) {
    let mut shown = None;
    while pictures.changed().await.is_ok() {
        let Some(screen) = screen.upgrade() else {
            return;
        };
        screen.hungry.notified().await;
        let raw = pictures.borrow_and_update().clone();
        // Some apps draw the same again and again.
        if raw == shown {
            screen.hungry.notify_one();
            continue;
        }
        shown.clone_from(&raw);
        let Some(raw) = raw else { continue };
        match tokio::task::spawn_blocking(move || raw.jpeg()).await {
            Ok(Ok(jpeg)) => {
                screen.say(None);
                screen.picture.send_replace(Some(jpeg.into()));
            }
            Ok(Err(error)) => tracing::warn!(%error, "a picture of a device was not made"),
            Err(_) => return,
        }
    }
}

/// Shows a device until nobody looks (`Ok`), somebody wants another size (`Ok`) or it breaks.
pub(super) async fn show(
    devices: &Devices,
    target: &Target,
    screen: &Weak<Screen>,
    size: Size,
    wanted: &mut watch::Receiver<Option<Size>>,
    acts: &mut mpsc::Receiver<Order>,
) -> Result<(), DeviceError> {
    let emulator = match devices.endpoint(target).await {
        Some(endpoint) => Source::emulator(target, &endpoint, size)
            .await
            .inspect_err(|error| tracing::debug!(%error, "an emulator is shown over adb"))
            .ok(),
        None => None,
    };
    let mut source = match emulator {
        Some(source) => source,
        None => Source::phone(target, size).await?,
    };
    let of_phone = matches!(source.hand, Hand::Phone(..));
    let mut encoder = JoinSet::new();
    encoder.spawn(encode(screen.clone(), source.pictures.clone()));
    let enough = |now: Size| {
        if of_phone {
            video_size(now) <= video_size(size)
        } else {
            now == size
        }
    };
    loop {
        let scrolling = source.scrolling();
        tokio::select! {
            order = acts.recv() => {
                let Some(mut order) = order else { return Ok(()) };
                // Of the movements that came meanwhile only the last counts.
                loop {
                    let later = acts.try_recv().ok();
                    match (order, &later) {
                        (Order::Act(act), Some(Order::Act(later))) if act.replaced_by(later) => {}
                        (Order::Act(act), _) => source.act(act).await?,
                        // It may have stopped waiting.
                        (Order::Tell(done), _) => drop(done.send(())),
                    }
                    match later {
                        Some(later) => order = later,
                        None => break,
                    }
                }
            }
            () = tokio::time::sleep_until(scrolling.unwrap_or_else(Instant::now)), if scrolling.is_some() => {
                source.scroll_on().await?;
            }
            changed = wanted.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                let now = *wanted.borrow_and_update();
                match now {
                    Some(now) if enough(now) => {}
                    Some(_) => return Ok(()),
                    None => {
                        let back = tokio::time::timeout(LINGER, wanted.wait_for(Option::is_some)).await;
                        let back = back.ok().and_then(Result::ok).and_then(|size| *size);
                        if !back.is_some_and(enough) {
                            return Ok(());
                        }
                    }
                }
            }
            broken = source.reader.join_next() => {
                return match broken {
                    Some(Ok(broken)) => Err(broken.into()),
                    _ => Err(Broken::Video("its reader ended".to_owned()).into()),
                };
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use sha2::{Digest as _, Sha256};

    use super::*;

    /// Six pictures of a scrolled list as an Android device encodes them, each with its length
    /// before it. ffmpeg decodes the last one to the bytes with this hash.
    #[test]
    fn video_is_decoded_to_the_bit() {
        let mut rest: &[u8] = include_bytes!("../../tests/fake/screen.h264");
        let mut decoder = Decoder::new();
        let mut last = None;
        while let Some((length, after)) = rest.split_first_chunk() {
            let (unit, after) = after.split_at(u32::from_le_bytes(*length) as usize);
            last = decoder.decode(unit).unwrap().or(last);
            rest = after;
        }
        let last = last.unwrap();
        assert_eq!((last.width, last.height), (144, 320));
        let hash = Sha256::new()
            .chain_update(&last.y)
            .chain_update(&last.u)
            .chain_update(&last.v)
            .finalize();
        let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(
            hash,
            "1adade8004bb4545c92fcf1f47c4b219732499e41548e59464ac95eff3e63f75"
        );
    }
}
