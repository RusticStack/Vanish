use tokio::net::TcpStream;

use super::{AdbError, wire};

/// A device as adb lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) serial: String,
    /// "device" when it can be used; "offline", "unauthorized", "no permissions" and others.
    pub(crate) state: String,
    pub(crate) model: Option<String>,
    /// Another number after each connection.
    pub(crate) transport: Option<u64>,
}

/// Tells the devices at once and again after each change. Nothing is asked in between.
pub(crate) struct Track(TcpStream);

impl Track {
    pub(super) fn new(stream: TcpStream) -> Self {
        Self(stream)
    }

    pub(crate) async fn next(&mut self) -> Result<Vec<Listed>, AdbError> {
        Ok(listed(&wire::text(&mut self.0).await?))
    }
}

fn listed(text: &str) -> Vec<Listed> {
    text.lines().filter_map(line).collect()
}

fn line(line: &str) -> Option<Listed> {
    let (serial, rest) = line.trim().split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let state = if rest.starts_with("no permissions") {
        "no permissions"
    } else {
        rest.split_whitespace().next()?
    };
    let value = |key: &str| {
        rest.split_whitespace()
            .find_map(|word| word.strip_prefix(key)?.strip_prefix(':'))
    };
    Some(Listed {
        serial: serial.to_owned(),
        state: state.to_owned(),
        model: value("model").map(|model| model.replace('_', " ")),
        transport: value("transport_id").and_then(|id| id.parse().ok()),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_adb_lists() {
        let text = "\
emulator-5580          device product:sdk_gphone64_x86_64 model:sdk_gphone64_x86_64 device:emu64xa transport_id:1
39121FDJH000AA         unauthorized usb:1-2 transport_id:4
R5CT                   no permissions (user in plugdev group; are your udev rules wrong?); see [http://developer.android.com/tools/device.html] usb:1-3 transport_id:5
192.168.1.20:5555      offline transport_id:9
";
        let read: Vec<_> = listed(text)
            .into_iter()
            .map(|device| (device.serial, device.state, device.model, device.transport))
            .collect();
        let line = |serial: &str, state: &str, model: Option<&str>, id| {
            (
                serial.to_owned(),
                state.to_owned(),
                model.map(str::to_owned),
                Some(id),
            )
        };
        assert_eq!(
            read,
            [
                line("emulator-5580", "device", Some("sdk gphone64 x86 64"), 1),
                line("39121FDJH000AA", "unauthorized", None, 4),
                line("R5CT", "no permissions", None, 5),
                line("192.168.1.20:5555", "offline", None, 9),
            ]
        );
        assert_eq!(listed(""), []);
    }
}
