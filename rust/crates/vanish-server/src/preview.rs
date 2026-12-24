//! The paths of the browser's streams and files, and how the server sets the browser up.

use std::sync::Arc;
use std::time::Duration;

use http::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use http::{Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use hyper::body::Incoming;
use serde_json::json;
use vanish_assets::FileBody;
use vanish_http::{Body, empty, json_response, websocket};
use vanish_preview::browsers::BrowsersOptions;
use vanish_preview::install::Install;
use vanish_preview::{Preview, PreviewOptions, UploadError};
use vanish_preview_wire::stream::{self, Open};
use vanish_preview_wire::upload::{Part, Reader};
use vanish_settings::paths::DataPaths;

use crate::server::Server;

/// Only a pause this long ends an upload, however slow the link is.
const PAUSE: Duration = Duration::from_secs(30);

/// No browser runs, and none is downloaded, before the first tab is opened.
pub(crate) fn start(
    paths: &DataPaths,
    #[cfg(target_os = "linux")] scopes: &Arc<vanish_terminal::process::AgentScopes>,
) -> Preview {
    #[cfg(target_os = "linux")]
    let launcher = Some(in_a_scope(scopes));
    #[cfg(not(target_os = "linux"))]
    let launcher = None;
    Preview::new(PreviewOptions {
        browsers: BrowsersOptions {
            folder: paths.state_dir.join("server-browser"),
            install: Install::new(&paths.base_dir),
            setup_command: crate::cli::browser_setup(&paths.base_dir),
            launcher,
            scripts: Vec::new(),
            idle: None,
        },
        attachments: paths.attachments_dir.clone(),
        screenshots: paths.browser_artifacts_dir.clone(),
        unwatched: None,
        runtime: tokio::runtime::Handle::current(),
    })
}

/// A browser that takes all memory is ended before the server is.
#[cfg(target_os = "linux")]
fn in_a_scope(
    scopes: &Arc<vanish_terminal::process::AgentScopes>,
) -> vanish_preview::browsers::Launcher {
    let scopes = Arc::clone(scopes);
    Arc::new(move |browser, mut arguments| {
        let scopes = Arc::clone(&scopes);
        Box::pin(async move {
            // A path that is no text cannot be handed on: that browser stays with the server.
            let Some(command) = browser.to_str().map(str::to_owned) else {
                return (browser, arguments);
            };
            let placed = scopes
                .wrap(vanish_terminal::process::WrapInput {
                    command,
                    name: "preview-browser".to_owned(),
                    ..Default::default()
                })
                .await;
            arguments.splice(0..0, placed.args.into_iter().map(Into::into));
            (placed.command.into(), arguments)
        })
    })
}

/// Answers a path below [`stream::PATH`].
pub(crate) async fn answer(server: Arc<Server>, mut request: Request<Incoming>) -> Response<Body> {
    let query = request.uri().query().unwrap_or_default().to_owned();
    let path = request
        .uri()
        .path()
        .strip_prefix(stream::PATH)
        .unwrap_or_default();
    match (path, request.method()) {
        ("/ws", &Method::GET) => {
            let Some(open) = Open::parse(&query) else {
                return empty(StatusCode::BAD_REQUEST);
            };
            websocket(&mut request, move |socket| async move {
                let stop = server.stop.clone();
                server
                    .preview
                    .watch(&open, socket, stop.cancelled_owned())
                    .await;
            })
        }
        ("/download", &Method::GET) => download(&server, &query).await,
        ("/upload", &Method::POST) => upload(&server, &query, request.into_body()).await,
        _ => empty(StatusCode::NOT_FOUND),
    }
}

async fn download(server: &Server, query: &str) -> Response<Body> {
    let saved = stream::parse_query(query, "id")
        .and_then(|(thread, tab, id)| server.preview.download(&thread, &tab, &id));
    let Some((path, _)) = saved else {
        return empty(StatusCode::NOT_FOUND);
    };
    let file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(%error, "a downloaded file cannot be read");
            return empty(StatusCode::NOT_FOUND);
        }
    };
    let Ok(size) = file.metadata().await.map(|about| about.len()) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let body = FileBody::of(file.into_std().await, size);
    let mut response = Response::new(body.boxed_unsync());
    let headers = response.headers_mut();
    headers.insert(CONTENT_LENGTH, size.into());
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    response
}

/// Files of the viewer's computer for the page's file picker.
async fn upload(server: &Server, query: &str, mut body: Incoming) -> Response<Body> {
    let refused = |status, message: &str| json_response(status, &json!({ "message": message }));
    let upload = stream::parse_query(query, "chooser")
        .and_then(|(thread, tab, chooser)| server.preview.upload(&thread, &tab, &chooser));
    let Some(mut upload) = upload else {
        return refused(StatusCode::NOT_FOUND, &UploadError::Closed.to_string());
    };
    let mut reader = Reader::default();
    let taken = async {
        loop {
            let frame = match tokio::time::timeout(PAUSE, body.frame()).await {
                Ok(Some(Ok(frame))) => frame,
                Ok(None) => break,
                Ok(Some(Err(_))) | Err(_) => return Ok(false),
            };
            let Some(bytes) = frame.data_ref() else {
                continue;
            };
            let mut bytes = &bytes[..];
            loop {
                match reader.next(&mut bytes) {
                    Ok(Some(Part::File { name, .. })) => upload.file(&name).await?,
                    Ok(Some(Part::Bytes(part))) => upload.write(part).await?,
                    Ok(None) => break,
                    Err(_) => return Ok(false),
                }
            }
        }
        Ok::<_, UploadError>(reader.is_complete())
    };
    let ended = match taken.await {
        Ok(true) => upload.finish().await,
        Ok(false) => return refused(StatusCode::BAD_REQUEST, "The files did not arrive whole."),
        Err(error) => Err(error),
    };
    match ended {
        Ok(()) => empty(StatusCode::NO_CONTENT),
        Err(error @ UploadError::TooLarge) => {
            refused(StatusCode::PAYLOAD_TOO_LARGE, &error.to_string())
        }
        Err(error @ UploadError::Closed) => refused(StatusCode::NOT_FOUND, &error.to_string()),
        Err(error @ UploadError::Storage(_)) => {
            tracing::warn!(%error, "files for a page could not be stored");
            refused(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
        }
    }
}
