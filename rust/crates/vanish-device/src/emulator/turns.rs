//! How Android has turned the screen. An emulator turns its pictures as it is held, which is another
//! way while an app wants to be wide or nothing may turn.

use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::sync::watch;

use crate::adb::{Adb, AdbError};

const ASK: &str =
    "dumpsys window displays | grep -A8 'mDisplayId=0 ' | grep -m1 -o 'mRotation=[A-Z_]*[0-9]*'";

/// Quarter turns to the left, when it tells.
pub(crate) async fn now(adb: &Adb, serial: &str) -> Option<u8> {
    read(&adb.text(serial, ASK).await.ok()?)
}

/// Tells `turns` now and after each change, until the device is gone.
pub(crate) async fn follow(
    adb: &Adb,
    serial: &str,
    turns: &watch::Sender<Option<u8>>,
) -> Result<(), AdbError> {
    // Android notes there whatever changes for all apps. What was started ends when nobody reads.
    let command = format!(
        "exec:ask() {{ {ASK}; }}; {{ ask; logcat -b events -T 1 -s configuration_changed | while read -r line; do ask; done; }} & cat >/dev/null; kill 0"
    );
    let mut lines = BufReader::new(adb.open(serial, &command).await?).lines();
    while let Some(line) = lines.next_line().await? {
        if let Some(now) = read(&line) {
            turns.send_if_modified(|turns| turns.replace(now) != Some(now));
        }
    }
    Ok(())
}

/// Reads "mRotation=ROTATION_90", and "mRotation=1" of older versions.
fn read(line: &str) -> Option<u8> {
    let (_, turned) = line.trim().split_once("mRotation=")?;
    match turned.trim_start_matches("ROTATION_") {
        "0" => Some(0),
        "1" | "90" => Some(1),
        "2" | "180" => Some(2),
        "3" | "270" => Some(3),
        _ => None,
    }
}
