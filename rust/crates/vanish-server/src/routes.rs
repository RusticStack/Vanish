//! The HTTP paths besides the socket.

use std::sync::Arc;
use std::time::Duration;

use http::header::{CONTENT_LENGTH, HeaderName, HeaderValue};
use http::{HeaderMap, Method, Request, Response, StatusCode};
use hyper::body::Incoming;
use indexmap::IndexMap;
use vanish_http::{Body, FromThisPc, empty, json_response, read_body};
use vanish_workflows::{HookHttpRequest, handle_hook};

use crate::server::Server;

/// Ends the server as Ctrl+C does. For the app on this PC, which decides when it quits.
const SHUTDOWN: &str = "/api/shutdown";
const UPLOADS: &str = "/api/attachments/upload/";
const HOOKS: &str = "/api/hooks/";
/// A little more than a webhook may carry, so that the refusal is the webhook's own.
const HOOK_BODY: usize = vanish_workflows::hook::MAX_BODY_BYTES + 1;
const HOOK_WITHIN: Duration = Duration::from_secs(30);

pub(crate) async fn answer(server: Arc<Server>, request: Request<Incoming>) -> Response<Body> {
    let path = request.uri().path();
    if let Some((id, token)) = path
        .strip_prefix(HOOKS)
        .and_then(|rest| rest.split_once('/'))
        .filter(|(_, token)| !token.contains('/'))
        .and_then(|(id, token)| Some((decoded(id)?, decoded(token)?)))
    {
        return hook(&server, request, id, token).await;
    }
    if path == SHUTDOWN && request.method() == Method::POST {
        if request.extensions().get::<FromThisPc>().is_none() {
            return empty(StatusCode::FORBIDDEN);
        }
        server.asked_to_end.notify_one();
        return empty(StatusCode::ACCEPTED);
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

/// A webhook of a workflow or a scheduled task. Its address is the secret; nothing else is asked.
async fn hook(
    server: &Server,
    request: Request<Incoming>,
    hook_id: String,
    token: String,
) -> Response<Body> {
    let (head, body) = request.into_parts();
    let known = [Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::HEAD];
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
