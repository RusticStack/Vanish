//! The answers below `/api/assets/` and `/api/attachments/upload/`.

use std::fmt::Display;
use std::fs::File;
use std::io::{self, Read as _};
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, header};
use http_body_util::BodyExt as _;
use percent_encoding::percent_decode_str;
use sha2::{Digest as _, Sha256};
use vanish_http::{Body, empty, full, matches_if_none_match};
use vanish_workspace::assets::{RenderIntent, ResolvedAsset};
use vanish_workspace::attachments::{UPLOAD_ROUTE_PREFIX, UploadClaims, upload_claims};
use vanish_workspace::media::extension;
use vanish_workspace::serve;

use crate::body::{BodyReader, FileBody, Patience, drain};
use crate::images::{Image, icns_png};
use crate::token::Claims;
use crate::{Assets, now_ms, scripts};

/// Uploads up to this size must arrive within [`UPLOAD_LIMIT`]; larger ones must not pause as long.
const LARGE_UPLOAD: u64 = 50 * 1024 * 1024;
const UPLOAD_LIMIT: Duration = Duration::from_secs(5 * 60);
/// An MCP app's page, with room for the policy stored in it.
const MCP_APP_LIMIT: u64 = (5 * 1024 + 128) * 1024;
const ICNS_LIMIT: u64 = 32 * 1024 * 1024;
const ICON_MIN_WIDTH: usize = 96;
const HTML: &str = "text/html; charset=utf-8";

enum Answer {
    Missing,
    /// Bytes that are no file of their own.
    Bytes(Image),
    /// With what follows the file.
    File(serve::Response, &'static str),
    AppTooLarge,
}

/// What a request asks for, kept across the move to a blocking thread.
struct Asked {
    token: String,
    relative: String,
    head: bool,
    range: Option<String>,
    if_range: bool,
    if_none_match: Option<String>,
    fullscreen: bool,
    /// A frame is opening the page, rather than a script reading it.
    navigation: bool,
}

fn text(status: StatusCode, message: impl Into<String>) -> Response<Body> {
    let mut response = Response::new(full(message.into()));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

fn not_found() -> Response<Body> {
    text(StatusCode::NOT_FOUND, "Not Found")
}

fn internal_error() -> Response<Body> {
    text(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error")
}

fn value(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn bytes_response(image: Image, asked: &Asked) -> Option<Response<Body>> {
    let hash: String = Sha256::digest(&image.bytes)
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let etag = format!("W/\"b-{hash}\"");
    let current = asked
        .if_none_match
        .as_deref()
        .is_some_and(|value| matches_if_none_match(value, &etag));
    let mut response = if current {
        empty(StatusCode::NOT_MODIFIED)
    } else {
        empty(StatusCode::OK)
    };
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::ETAG, HeaderValue::from_str(&etag).ok()?);
    if current {
        headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        return Some(response);
    }
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&image.mime_type).ok()?,
    );
    headers.insert(header::CONTENT_LENGTH, image.bytes.len().into());
    if !asked.head {
        *response.body_mut() = full(image.bytes);
    }
    Some(response)
}

/// `None` when a header cannot be sent; one that keeps a page in its sandbox must not be dropped.
fn file_response(answer: serve::Response, tail: &'static str) -> Option<Response<Body>> {
    let body = match answer.body {
        serve::Body::Empty => full(Bytes::new()),
        serve::Body::Bytes(bytes) => full(bytes),
        serve::Body::File(file) => FileBody::new(file, tail).boxed_unsync(),
    };
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::from_u16(answer.status).ok()?;
    for (name, value) in answer.headers {
        response.headers_mut().insert(
            HeaderName::from_bytes(name.as_bytes()).ok()?,
            HeaderValue::from_str(&value).ok()?,
        );
    }
    Some(response)
}

/// Drops what describes the file as it is on disk, for an answer that differs from it.
fn forget_file(answer: &mut serve::Response) {
    answer.headers.retain(|(name, _)| {
        !["etag", "last-modified", "accept-ranges", "content-length"]
            .iter()
            .any(|dropped| name.eq_ignore_ascii_case(dropped))
    });
}

fn mcp_app(mut asset: ResolvedAsset, asked: &Asked) -> io::Result<Answer> {
    let mut bytes = Vec::new();
    File::open(&asset.path)?
        .take(MCP_APP_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MCP_APP_LIMIT {
        return Ok(Answer::AppTooLarge);
    }
    let proof = asset.mcp_app_document_proof.take();
    let page = scripts::mcp_app(
        &String::from_utf8_lossy(&bytes),
        proof.is_none() || asked.navigation,
        proof.as_deref(),
    );
    let head = serve::Request {
        head: true,
        ..serve::Request::default()
    };
    let mut answer = serve::respond(asset, head, b"")?;
    forget_file(&mut answer);
    if proof.is_some() {
        answer
            .headers
            .retain(|(name, _)| !name.eq_ignore_ascii_case("cache-control"));
        answer
            .headers
            .push(("Cache-Control", "private, no-store".to_owned()));
    }
    answer
        .headers
        .push(("Referrer-Policy", "no-referrer".to_owned()));
    answer
        .headers
        .push(("Content-Length", page.len().to_string()));
    if !asked.head {
        answer.body = serve::Body::Bytes(page.into_bytes());
    }
    Ok(Answer::File(answer, ""))
}

fn file(asset: ResolvedAsset, asked: &Asked) -> io::Result<Answer> {
    if asset.render_intent == Some(RenderIntent::McpApp) && !asset.download {
        return mcp_app(asset, asked);
    }
    // Browsers cannot draw an .icns; only project icons are ever served from one.
    if asset.file.is_none() && !asset.download && extension(&asset.path) == ".icns" {
        let mut bytes = Vec::new();
        File::open(&asset.path)?
            .take(ICNS_LIMIT)
            .read_to_end(&mut bytes)?;
        return Ok(
            icns_png(&bytes, ICON_MIN_WIDTH).map_or(Answer::Missing, |bytes| {
                Answer::Bytes(Image {
                    mime_type: "image/png".to_owned(),
                    bytes,
                })
            }),
        );
    }
    let request = serve::Request {
        head: asked.head,
        range: asked.range.as_deref().filter(|_| !asked.fullscreen),
        if_range: asked.if_range,
        if_none_match: asked.if_none_match.as_deref(),
    };
    let download = asset.download;
    let mut answer = serve::respond(asset, request, scripts::PREVIEW_SCROLL.as_bytes())?;
    let whole_page = asked.fullscreen
        && !download
        && answer.status == 200
        && answer.header("Content-Type") == Some(HTML);
    if whole_page && let serve::Body::File(page) = &answer.body {
        let length = page.limit() + scripts::ESCAPE.len() as u64;
        forget_file(&mut answer);
        answer.headers.push(("Content-Length", length.to_string()));
        return Ok(Answer::File(answer, scripts::ESCAPE));
    }
    Ok(Answer::File(answer, ""))
}

/// Whether a page can load this file at all; anything else is no part of it.
fn is_dependency(path: &str) -> bool {
    !path.contains(['\0', ':'])
        && !path
            .split(['/', '\\'])
            .any(|part| part.is_empty() || part.starts_with('.'))
}

impl Assets {
    /// Answers a request below `/api/assets/` or `/api/attachments/upload/`; anything else is
    /// not found. The signature in the address is what lets a request in.
    pub async fn answer<B>(&self, request: Request<B>) -> Response<Body>
    where
        B: hyper::body::Body<Data = Bytes> + Send + Unpin + 'static,
        B::Error: Display,
    {
        let path = request.uri().path().to_owned();
        let head = request.method() == Method::HEAD;
        if head || request.method() == Method::GET {
            let Some((token, relative)) = path
                .strip_prefix(vanish_http::ASSETS)
                .and_then(|rest| rest.split_once('/'))
            else {
                return not_found();
            };
            let headers = request.headers();
            let fullscreen = request.uri().query().is_some_and(|query| {
                query
                    .split('&')
                    .any(|pair| pair.split('=').next() == Some(scripts::FULLSCREEN_PARAM))
            });
            let sent = |name: &str, expected: &str| {
                value(headers, name).is_none_or(|value| value == expected)
            };
            let asked = Asked {
                token: token.to_owned(),
                relative: relative.to_owned(),
                head,
                range: value(headers, header::RANGE).map(str::to_owned),
                if_range: headers.contains_key(header::IF_RANGE),
                if_none_match: value(headers, header::IF_NONE_MATCH).map(str::to_owned),
                fullscreen,
                navigation: !headers.contains_key(header::ORIGIN)
                    && sent("sec-fetch-mode", "navigate")
                    && sent("sec-fetch-dest", "iframe"),
            };
            return self.asset(asked).await;
        }
        let token = path
            .strip_prefix(UPLOAD_ROUTE_PREFIX)
            .and_then(|rest| rest.strip_prefix('/'));
        match token {
            Some(token) if request.method() == Method::POST => {
                let claims = upload_claims(&self.signer, token, now_ms());
                self.upload(claims, request).await
            }
            _ => not_found(),
        }
    }

    async fn asset(&self, asked: Asked) -> Response<Body> {
        let now = now_ms();
        let Some(claims) = self.tokens.verify(&asked.token, now) else {
            return not_found();
        };
        if let Claims::ToolOutputImage {
            thread_id,
            item_id,
            index,
            ..
        } = &claims
        {
            return match self.tool_image(thread_id, item_id, *index).await {
                Ok(Some(image)) => bytes_response(image, &asked).unwrap_or_else(internal_error),
                Ok(None) => not_found(),
                Err(error) => {
                    tracing::error!(%error, "a tool's image could not be read");
                    not_found()
                }
            };
        }
        let this = self.clone();
        let served = tokio::task::spawn_blocking(move || {
            let answer = this.serve(claims, &asked, now);
            (asked, answer)
        });
        match served.await {
            Ok((asked, Ok(Answer::Bytes(image)))) => bytes_response(image, &asked),
            Ok((_, Ok(Answer::File(answer, tail)))) => file_response(answer, tail),
            Ok((_, Ok(Answer::Missing))) => Some(not_found()),
            Ok((_, Ok(Answer::AppTooLarge))) => Some(text(
                StatusCode::PAYLOAD_TOO_LARGE,
                "MCP app is too large to preview.",
            )),
            Ok((_, Err(error))) => {
                tracing::warn!(%error, "an asset could not be read");
                None
            }
            Err(error) => {
                tracing::error!(%error, "an asset could not be served");
                None
            }
        }
        .unwrap_or_else(internal_error)
    }

    fn serve(&self, claims: Claims, asked: &Asked, now_ms: u64) -> io::Result<Answer> {
        if let Some((page, folder)) = claims.page()
            && let Ok(name) = percent_decode_str(&asked.relative).decode_utf8()
            && is_dependency(&name)
        {
            self.revisions.observe(&page, &format!("{folder}{name}"));
        }
        match self.files.resolve(&asked.token, &asked.relative, now_ms) {
            Some(asset) => file(asset, asked),
            None => Ok(Answer::Missing),
        }
    }

    async fn upload<B>(&self, claims: Option<UploadClaims>, request: Request<B>) -> Response<Body>
    where
        B: hyper::body::Body<Data = Bytes> + Send + Unpin + 'static,
        B::Error: Display,
    {
        let length = request
            .headers()
            .get(header::CONTENT_LENGTH)
            .map(|length| length.to_str().ok().and_then(|text| text.parse().ok()));
        let mut body = request.into_body();
        let Some(claims) = claims else {
            drain(&mut body).await;
            return not_found();
        };
        if length.is_some_and(|length: Option<u64>| length != Some(claims.size_bytes)) {
            drain(&mut body).await;
            return text(
                StatusCode::BAD_REQUEST,
                "Content-Length must match the upload size.",
            );
        }
        let patience = if claims.size_bytes > LARGE_UPLOAD {
            Patience::Pause(UPLOAD_LIMIT)
        } else {
            Patience::Whole(UPLOAD_LIMIT)
        };
        let mut reader = BodyReader::new(body, patience);
        let store = self.store.clone();
        let stored = tokio::task::spawn_blocking(move || {
            let stored = store.store(&claims, &mut reader);
            (stored, reader)
        });
        match stored.await {
            Ok((Ok(()), _)) => empty(StatusCode::NO_CONTENT),
            Ok((Err(_), reader)) if reader.timed_out => {
                text(StatusCode::REQUEST_TIMEOUT, "The upload took too long.")
            }
            Ok((Err(error), mut reader)) => {
                drain(&mut reader.body).await;
                let status =
                    StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                text(status, error.detail)
            }
            Err(error) => {
                tracing::error!(%error, "an upload could not be stored");
                internal_error()
            }
        }
    }
}
