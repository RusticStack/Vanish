//! `/ws`: the protocol version, then the upgrade into `vanish-rpc`.

use http::{HeaderValue, Request, Response, StatusCode, header};
use hyper::body::Incoming;
use hyper::upgrade::Upgraded;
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

/// Agrees to a WebSocket and gives the answer that says so; none when none was asked for properly.
fn agree(headers: &http::HeaderMap, compression: Compression) -> Option<(Upgrade, Response<Body>)> {
    let key = headers
        .get(header::SEC_WEBSOCKET_KEY)
        .and_then(|value| value.to_str().ok())
        .filter(|_| {
            contains_token(headers, header::UPGRADE, "websocket")
                && contains_token(headers, header::CONNECTION, "upgrade")
                && headers
                    .get(header::SEC_WEBSOCKET_VERSION)
                    .is_some_and(|version| version == "13")
        })?;
    let extensions: Vec<&str> = headers
        .get_all(header::SEC_WEBSOCKET_EXTENSIONS)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect();
    let extensions = (!extensions.is_empty()).then(|| extensions.join(", "));
    let upgrade = Upgrade::accept(key, extensions.as_deref(), compression).ok()?;
    let mut response = empty(StatusCode::SWITCHING_PROTOCOLS);
    for (name, value) in &upgrade.headers {
        response.headers_mut().insert(
            header::HeaderName::from_bytes(name.as_bytes()).ok()?,
            HeaderValue::from_str(value).ok()?,
        );
    }
    Some((upgrade, response))
}

/// Makes a request of [`App::route`] a WebSocket for something else than the RPC, such as pictures,
/// and runs `serve` with it. Never compressed. Answers 400 to a request that is no upgrade.
pub fn websocket<F>(
    request: &mut Request<Incoming>,
    serve: impl FnOnce(WebSocket<TokioIo<Upgraded>>) -> F + Send + 'static,
) -> Response<Body>
where
    F: Future<Output = ()> + Send,
{
    let Some((upgrade, response)) = agree(request.headers(), Compression::Off) else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let io = hyper::upgrade::on(request);
    tokio::spawn(async move {
        if let Ok(io) = io.await {
            serve(WebSocket::server(TokioIo::new(io), &upgrade)).await;
        }
    });
    response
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
    // Between programs on one PC, compressing costs more than it saves.
    let compression = if local {
        Compression::Off
    } else {
        Compression::Deflate
    };
    let Some((upgrade, response)) = agree(request.headers(), compression) else {
        return empty(StatusCode::BAD_REQUEST);
    };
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
