//! The paths of the devices' screens, and how the server sets the devices up.

use std::sync::Arc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use vanish_contracts::DeviceErrorReason as Reason;
use vanish_device::{Devices, DevicesOptions};
use vanish_device_wire::{self as wire, Open};
use vanish_http::{Body, empty, json_response, websocket};
use vanish_settings::paths::DataPaths;
use vanish_settings::settings::Settings;

use crate::server::Server;

/// Nothing of the Android SDK is looked for or started before somebody asks for devices.
pub(crate) fn start(paths: &DataPaths, settings: &Settings) -> Devices {
    let devices = Devices::new(DevicesOptions {
        logs: paths.logs_dir.clone(),
        variables: Box::new(|name| std::env::var_os(name)),
    });
    configure(&devices, settings);
    devices
}

/// Settings that cannot be read leave everything as it is, which at the start is switched off.
fn configure(devices: &Devices, settings: &Settings) {
    let Ok(settings) = settings.get() else {
        return;
    };
    devices.configure(
        settings.enable_device_support,
        settings.enable_agent_device_access,
    );
}

/// Takes over the settings after each change.
pub(crate) async fn follow_settings(devices: Devices, settings: Arc<Settings>) {
    let mut changes = settings.subscribe();
    loop {
        configure(&devices, &settings);
        if matches!(changes.recv().await, Err(RecvError::Closed)) {
            return;
        }
    }
}

/// Answers a path below [`wire::PATH`].
pub(crate) async fn answer(server: Arc<Server>, mut request: Request<Incoming>) -> Response<Body> {
    let query = request.uri().query().unwrap_or_default().to_owned();
    let path = request.uri().path().strip_prefix(wire::PATH);
    match (path.unwrap_or_default(), request.method()) {
        ("/ws", &Method::GET) => {
            let Some(open) = Open::parse(&query) else {
                return empty(StatusCode::BAD_REQUEST);
            };
            websocket(&mut request, move |socket| async move {
                let stop = server.stop.clone();
                let stream = server.devices.stream(open, socket, stop.cancelled_owned());
                stream.await;
            })
        }
        ("/screenshot", &Method::GET) => {
            let Some(device) = wire::device(&query) else {
                return empty(StatusCode::BAD_REQUEST);
            };
            screenshot(&server, &device).await
        }
        _ => empty(StatusCode::NOT_FOUND),
    }
}

async fn screenshot(server: &Server, device: &str) -> Response<Body> {
    let png = match server.devices.screenshot(device).await {
        Ok(png) => png,
        Err(error) => {
            let status = match error.reason {
                Reason::Off | Reason::NotFound => StatusCode::NOT_FOUND,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            return json_response(status, &json!(error));
        }
    };
    let body = Full::new(png).map_err(|never| match never {});
    let mut response = Response::new(body.boxed_unsync());
    let png = HeaderValue::from_static("image/png");
    response.headers_mut().insert(CONTENT_TYPE, png);
    response
}
