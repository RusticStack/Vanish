//! `/ws`: the protocol version, then the upgrade into `vanish-rpc`.

use http::{HeaderValue, Request, Response, StatusCode, header};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use serde_json::json;
use vanish_rpc::ServeOptions;
use vanish_rpc::ws::{Compression, Upgrade, WebSocket, close_code};

use crate::server::{Connection, stopped};
use crate::{App, Body, ORCHESTRATION_PROTOCOL, empty, json_response};

fn contains_token(headers: &http::HeaderMap, name: header::HeaderName, token: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|value| value.trim().eq_ignore_ascii_case(token))
}

pub(crate) fn upgrade<A: App>(
    app: &A,
    local: bool,
    from: Connection,
    request: &mut Request<Incoming>,
) -> Response<Body> {
    let query = request.uri().query().unwrap_or_default().to_owned();
    let protocol = url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == "orchestrationProtocol")
        .map(|(_, value)| value.into_owned());
    if protocol.as_deref() != Some(&ORCHESTRATION_PROTOCOL.to_string()) {
        return json_response(
            StatusCode::UPGRADE_REQUIRED,
            &json!({
                "code": "orchestration_protocol_incompatible",
                "message": format!(
                    "Update this client to one that supports orchestration protocol {ORCHESTRATION_PROTOCOL}."
                ),
                "orchestrationProtocolVersion": ORCHESTRATION_PROTOCOL,
            }),
        );
    }
    let headers = request.headers();
    let key = headers
        .get(header::SEC_WEBSOCKET_KEY)
        .and_then(|value| value.to_str().ok());
    let Some(key) = key.filter(|_| {
        contains_token(headers, header::UPGRADE, "websocket")
            && contains_token(headers, header::CONNECTION, "upgrade")
            && headers
                .get(header::SEC_WEBSOCKET_VERSION)
                .is_some_and(|version| version == "13")
    }) else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let extensions: Vec<&str> = headers
        .get_all(header::SEC_WEBSOCKET_EXTENSIONS)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect();
    let extensions = (!extensions.is_empty()).then(|| extensions.join(", "));
    // Between programs on one PC, compressing costs more than it saves.
    let compression = if local {
        Compression::Off
    } else {
        Compression::Deflate
    };
    let Ok(upgrade) = Upgrade::accept(key, extensions.as_deref(), compression) else {
        return empty(StatusCode::BAD_REQUEST);
    };

    let mut response = empty(StatusCode::SWITCHING_PROTOCOLS);
    for (name, value) in &upgrade.headers {
        match (
            header::HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            (Ok(name), Ok(value)) => response.headers_mut().insert(name, value),
            _ => return empty(StatusCode::INTERNAL_SERVER_ERROR),
        };
    }
    let io = hyper::upgrade::on(request);
    let service = app.rpc();
    let options = ServeOptions::from_query(&query);
    tokio::spawn(async move {
        let _held = from.held;
        let Ok(io) = io.await else {
            return;
        };
        let socket = WebSocket::server(TokioIo::new(io), &upgrade);
        let closed = async {
            stopped(from.stop).await;
            close_code::GOING_AWAY
        };
        vanish_rpc::serve(socket, service, options, closed).await;
    });
    response
}
