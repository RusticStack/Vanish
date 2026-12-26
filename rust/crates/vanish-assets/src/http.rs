//! The answers below `/api/assets/` and `/api/attachments/upload/`.

use std::fmt::Display;
use std::fs::File;
use std::io::{self, Read as _};
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, header};
use http_body_util::BodyExt as _;
use sha2::{Digest as _, Sha256};
use vanish_http::{Body, empty, full, matches_if_none_match};
use vanish_workspace::assets::ResolvedAsset;
use vanish_workspace::attachments::{UPLOAD_ROUTE_PREFIX, UploadClaims, upload_claims};
use vanish_workspace::media::extension;
use vanish_workspace::serve;

use crate::body::{BodyReader, FileBody, Patience, drain};
use crate::images::{Image, icns_png};
use crate::token::Claims;
use crate::{Assets, now_ms};

/// Uploads up to this size must arrive within [`UPLOAD_LIMIT`]; larger ones must not pause as long.
const LARGE_UPLOAD: u64 = 50 * 1024 * 1024;
const UPLOAD_LIMIT: Duration = Duration::from_secs(5 * 60);
const ICNS_LIMIT: u64 = 32 * 1024 * 1024;
const ICON_MIN_WIDTH: usize = 96;

enum Answer {
    Missing,
    /// Bytes that are no file of their own.
    Bytes(Image),
    File(serve::Response),
}

/// What a request asks for, kept across the move to a blocking thread.
struct Asked {
    token: String,
    relative: String,
    head: bool,
    range: Option<String>,
    if_range: bool,
    if_none_match: Option<String>,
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
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(&image.bytes);
    let mut etag_bytes = *b"W/\"b-00000000000000000000000000000000\"";
    for (index, &byte) in digest[..16].iter().enumerate() {
        etag_bytes[5 + index * 2] = HEX[usize::from(byte >> 4)];
        etag_bytes[6 + index * 2] = HEX[usize::from(byte & 0x0f)];
    }
    let etag = std::str::from_utf8(&etag_bytes).ok()?;
    let current = asked
        .if_none_match
        .as_deref()
        .is_some_and(|value| matches_if_none_match(value, etag));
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
    headers.insert(header::ETAG, HeaderValue::from_str(etag).ok()?);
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
fn file_response(answer: serve::Response) -> Option<Response<Body>> {
    let body = match answer.body {
        serve::Body::Empty => full(Bytes::new()),
        serve::Body::Bytes(bytes) => full(bytes),
        serve::Body::File(file) => FileBody::new(file).boxed_unsync(),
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

fn file(asset: ResolvedAsset, asked: &Asked) -> io::Result<Answer> {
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
        range: asked.range.as_deref(),
        if_range: asked.if_range,
        if_none_match: asked.if_none_match.as_deref(),
    };
    Ok(Answer::File(serve::respond(asset, request)?))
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
            let asked = Asked {
                token: token.to_owned(),
                relative: relative.to_owned(),
                head,
                range: value(headers, header::RANGE).map(str::to_owned),
                if_range: headers.contains_key(header::IF_RANGE),
                if_none_match: value(headers, header::IF_NONE_MATCH).map(str::to_owned),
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
        if let Some(Claims::ToolOutputImage {
            thread_id,
            item_id,
            index,
            ..
        }) = self.tokens.verify(&asked.token, now)
        {
            return match self.tool_image(&thread_id, &item_id, index).await {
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
            let answer = match this.files.resolve(&asked.token, &asked.relative, now) {
                Some(asset) => file(asset, &asked),
                None => Ok(Answer::Missing),
            };
            (asked, answer)
        });
        match served.await {
            Ok((asked, Ok(Answer::Bytes(image)))) => bytes_response(image, &asked),
            Ok((_, Ok(Answer::File(answer)))) => file_response(answer),
            Ok((_, Ok(Answer::Missing))) => Some(not_found()),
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
