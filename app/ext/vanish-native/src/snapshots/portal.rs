//! On Linux the desktop takes the picture: its screenshot portal asks the user what to capture.

use std::fs;

use ashpd::Error;
use ashpd::desktop::ResponseError;
use ashpd::desktop::screenshot::{Screenshot, ScreenshotProxy};
use ashpd::zbus::Connection;
use tokio::runtime::Builder;
use url::Url;

use super::{SnapShot, SnapShotWay, SnapShotWindow};

/// Each call has a connection of its own, which ends with the runtime that serves it.
fn wait<T>(work: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    let runtime = Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(work)
}

pub fn way() -> SnapShotWay {
    let version = wait(async {
        let portal = ScreenshotProxy::with_connection(Connection::session().await?).await?;
        Ok(portal.get_property::<u32>("version").await?)
    });
    match version {
        Ok(_) => SnapShotWay::Desktop,
        Err(_) => SnapShotWay::None,
    }
}

/// The desktop lists them itself.
pub fn windows() -> Result<Vec<SnapShotWindow>, String> {
    Ok(Vec::new())
}

pub fn take(_: Option<u32>) -> Result<Option<SnapShot>, String> {
    let answer = wait(async {
        let request = Screenshot::request().interactive(true).modal(true);
        let request = request.connection(Some(Connection::session().await?));
        request.send().await?.response()
    });
    let picture = match answer {
        Ok(picture) => picture,
        Err(Error::Response(ResponseError::Cancelled)) => return Ok(None),
        Err(error) => return Err(format!("The desktop gave no picture: {error}")),
    };
    let file = Url::parse(picture.uri().as_str())
        .ok()
        .and_then(|uri| uri.to_file_path().ok())
        .ok_or("The desktop did not say where the picture is.")?;
    let bytes =
        fs::read(&file).map_err(|error| format!("The picture could not be read: {error}"))?;
    // The message has a copy of its own, and nothing else is to stay on the disk.
    if let Err(error) = fs::remove_file(&file) {
        eprintln!("vanish: the desktop's copy of a picture stays: {error}");
    }
    Ok(Some(SnapShot {
        bytes,
        window: None,
    }))
}
