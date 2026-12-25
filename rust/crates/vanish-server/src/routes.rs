//! The HTTP paths besides the socket.

use std::sync::Arc;
use std::time::Duration;

use http::header::{CONTENT_LENGTH, HeaderName, HeaderValue};
use http::{HeaderMap, Method, Request, Response, StatusCode};
use hyper::body::Incoming;
use indexmap::IndexMap;
use serde_json::json;
use vanish_contracts::ThreadId;
use vanish_core::model::Error;
use vanish_http::{Body, FromThisPc, PeerAddress, empty, json_response, read_body};
use vanish_workflows::{HookHttpRequest, handle_hook};

use crate::host::{elsewhere, steps_elsewhere};
use crate::server::Server;

/// The tools of agents.
const MCP: &str = "/mcp";
/// Ends the server as Ctrl+C does, with `?when=idle` as soon as no agent works. For the app on
/// this PC, which decides when it quits, and starts the new server after an update.
const SHUTDOWN: &str = "/api/shutdown";
const UPLOADS: &str = "/api/attachments/upload/";
const THREADS: &str = "/api/orchestration/threads/";
/// A little more than a webhook may carry, so that the refusal is the webhook's own.
const HOOK_BODY: usize = vanish_workflows::hook::MAX_BODY_BYTES + 1;
const HOOK_WITHIN: Duration = Duration::from_secs(30);

pub(crate) async fn answer(server: Arc<Server>, request: Request<Incoming>) -> Response<Body> {
    let path = request.uri().path();
    if let Some((id, token)) = path
        .strip_prefix(vanish_http::HOOKS)
        .and_then(|rest| rest.split_once('/'))
        .filter(|(_, token)| !token.contains('/'))
        .and_then(|(id, token)| Some((decoded(id)?, decoded(token)?)))
    {
        return hook(&server, request, id, token).await;
    }
    if let Some(id) = path
        .strip_prefix(THREADS)
        .and_then(|rest| rest.strip_suffix("/history"))
        .filter(|id| !id.contains('/') && request.method() == Method::GET)
    {
        let id = decoded(id).and_then(|id| ThreadId::new(id).ok());
        let cursor = query(request.uri().query().unwrap_or_default(), "cursor");
        return history(&server, id, cursor.unwrap_or_default()).await;
    }
    if path == SHUTDOWN && request.method() == Method::POST {
        if request.extensions().get::<FromThisPc>().is_none() {
            return empty(StatusCode::FORBIDDEN);
        }
        if query(request.uri().query().unwrap_or_default(), "when").as_deref() == Some("idle") {
            server.end_at_rest();
        } else {
            server.asked_to_end.notify_one();
        }
        return empty(StatusCode::ACCEPTED);
    }
    if path == MCP || path.starts_with(vanish_mcp::RELAY) {
        // Agents run on this PC. Those of chats carry a token.
        return match server.mcp.get() {
            Some(mcp) if request.extensions().get::<FromThisPc>().is_some() => {
                Arc::clone(mcp).handle(request).await
            }
            _ => empty(StatusCode::NOT_FOUND),
        };
    }
    if path.starts_with(vanish_preview_wire::stream::PATH) {
        return crate::preview::answer(server, request).await;
    }
    if path.starts_with(crate::updates::PATH) {
        return crate::updates::answer(&server, request).await;
    }
    if path.starts_with(vanish_device_wire::PATH) {
        return crate::device::answer(server, request).await;
    }
    if path.starts_with(crate::ports::PATH) {
        return crate::ports::answer(server, request).await;
    }
    if path == elsewhere::PATH {
        return elsewhere::answer(server, request).await;
    }
    if path == steps_elsewhere::PATH {
        return steps_elsewhere::answer(server, request).await;
    }
    if path.starts_with(vanish_peers::PATH) {
        return server.peers.answer(request).await;
    }
    if path.starts_with(vanish_http::ASSETS) || path.starts_with(UPLOADS) {
        return server.assets.answer(request).await;
    }
    empty(StatusCode::NOT_FOUND)
}

fn decoded(part: &str) -> Option<String> {
    let decoded = percent_encoding::percent_decode_str(part).decode_utf8();
    decoded.ok().map(|text| text.into_owned())
}

fn query(query: &str, name: &str) -> Option<String> {
    let value = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value))?;
    decoded(value)
}

/// The rows of a chat before the ones a client has.
async fn history(server: &Server, id: Option<ThreadId>, cursor: String) -> Response<Body> {
    let refused = |status, tag: &str, code: &str, reason: &str| {
        json_response(
            status,
            &json!({ "_tag": tag, "code": code, "reason": reason }),
        )
    };
    let missing = || {
        let tag = "EnvironmentResourceNotFoundError";
        refused(StatusCode::NOT_FOUND, tag, "not_found", "thread_not_found")
    };
    let Some(id) = id else { return missing() };
    let store = &server.records.store;
    let page = store
        .read(move |conn| vanish_core::read::history_page(conn, &id, &cursor))
        .await;
    let error = match page.map(serde_json::to_value) {
        Ok(Ok(page)) => return json_response(StatusCode::OK, &page),
        Ok(Err(error)) => error.to_string(),
        Err(Error::ThreadNotFound { .. }) => return missing(),
        Err(Error::InvalidHistoryCursor) => {
            let tag = "EnvironmentRequestInvalidError";
            return refused(
                StatusCode::BAD_REQUEST,
                tag,
                "invalid_request",
                "invalid_history_cursor",
            );
        }
        Err(error) => error.to_string(),
    };
    tracing::error!(error, "could not read the history of a chat");
    empty(StatusCode::INTERNAL_SERVER_ERROR)
}

fn text_headers(headers: &HeaderMap) -> IndexMap<String, String> {
    let mut found: IndexMap<String, String> = IndexMap::new();
    for (name, value) in headers {
        let Ok(value) = value.to_str() else { continue };
        found
            .entry(name.as_str().to_owned())
            .and_modify(|all| {
                all.push_str(", ");
                all.push_str(value);
            })
            .or_insert_with(|| value.to_owned());
    }
    found
}

/// A webhook of a workflow or a scheduled task. Its address is the secret: the door asks for no app
/// header, only that the caller is this PC or a device of its owner.
async fn hook(
    server: &Server,
    request: Request<Incoming>,
    hook_id: String,
    token: String,
) -> Response<Body> {
    let (head, body) = request.into_parts();
    let peer = head.extensions.get::<PeerAddress>().map(|peer| peer.0);
    if let Some(peer) = peer
        && !server.wrong_tokens.admit(peer).await
    {
        let status = StatusCode::TOO_MANY_REQUESTS;
        return json_response(status, &json!({ "error": "rate_limited" }));
    }
    let known = [
        Method::GET,
        Method::POST,
        Method::PUT,
        Method::PATCH,
        Method::HEAD,
    ];
    if !known.contains(&head.method) {
        return empty(StatusCode::NOT_FOUND);
    }
    let announced = head
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|length| length.to_str().ok()?.parse::<u64>().ok());
    let body = if announced.is_some_and(|length| length >= HOOK_BODY as u64) {
        vec![0; HOOK_BODY]
    } else {
        match read_body(body, HOOK_BODY, HOOK_WITHIN).await {
            Ok(body) => body.to_vec(),
            // Too long or cut off; both are refused by their length.
            Err(_) => vec![0; HOOK_BODY],
        }
    };
    let answer = handle_hook(
        &server.scheduled,
        &server.workflows,
        HookHttpRequest {
            hook_id,
            token,
            method: head.method.as_str().to_owned(),
            path: head.uri.path().to_owned(),
            query: head.uri.query().unwrap_or_default().to_owned(),
            headers: text_headers(&head.headers),
            body,
        },
    )
    .await;
    if answer.status == 404
        && let Some(peer) = peer
    {
        server.wrong_tokens.wrong(peer);
    }
    let status = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = json_response(status, &answer.body);
    for (name, value) in answer.headers {
        response.headers_mut().insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    response
}
