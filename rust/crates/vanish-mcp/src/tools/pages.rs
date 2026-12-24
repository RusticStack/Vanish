//! Pages an agent shows in its chat (`toolkits/html`, `HtmlRender.ts`).

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::{Value, json};
use vanish_contracts::RuntimeMode;

use super::blocking;
use crate::caller::Call;
use crate::error::{Failure, ToolError};
use crate::host::{BrowserAnswer, PagePicture, PageShot};
use crate::page::{self, Page, PageError};

/// A row of the chat at its usual width, in CSS pixels, and the screen of a phone.
const COLUMN: u32 = 736;
const PHONE: u32 = 360;
const PREVIEW_WIDTHS: (i64, i64) = (240, 1600);
/// The height a chat keeps free for the page, and what it is without a picture.
const HEIGHTS: (u32, u32) = (80, 2000);
const HEIGHT: u32 = 320;
/// Higher pages are cut in the chat and whole where they open.
const MAX_HEIGHT: u32 = 4000;
const TITLE_LIMIT: usize = 200;
const HTML_LIMIT: usize = 512_000;
/// The page is shown without pictures when the browser needs longer.
const PICTURE_LIMIT: Duration = Duration::from_secs(6);
/// Long enough for the first start of a browser; a download has its own limit.
const PREVIEW_LIMIT: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
pub(crate) struct PreviewInput {
    path: Option<String>,
    html: Option<String>,
    width: Option<i64>,
}

#[derive(Deserialize)]
pub(super) struct RenderInput {
    path: Option<String>,
    html: Option<String>,
    title: String,
}

fn between(value: i64, (least, most): (i64, i64)) -> u32 {
    u32::try_from(value.clamp(least, most)).unwrap_or_default()
}

impl Call<'_> {
    /// Vanish reads files for the caller, so only a chat that reads files without asking may name
    /// one; another passes what its program already let it read.
    async fn page(
        &self,
        modes: RuntimeMode,
        path: Option<String>,
        html: Option<String>,
    ) -> Result<Page, Failure> {
        let local = modes == RuntimeMode::FullAccess;
        if path.is_some() == html.is_some() {
            return Err(Failure::invalid("Pass exactly one of html or path."));
        }
        if path.is_some() && !local {
            return Err(Failure::denied(
                "Pass html instead of path: only full-access threads may pass a path.",
            ));
        }
        if let Some(html) = &html
            && (html.is_empty() || html.encode_utf16().count() > HTML_LIMIT)
        {
            return Err(Failure::invalid(format!(
                "html must have 1 to {HTML_LIMIT} characters. Pass a larger page as path."
            )));
        }
        let page = blocking(move || {
            let html = match (html, path) {
                (Some(html), _) => html,
                (_, Some(path)) => page::read(&path)?,
                _ => String::new(),
            };
            Page::new(&html, local)
        })
        .await?;
        Ok(page?)
    }

    pub(crate) async fn preview_page(
        &self,
        input: PreviewInput,
    ) -> Result<BrowserAnswer, ToolError> {
        let caller = self.reads().await?;
        let page = self
            .page(caller.runtime_mode, input.path, input.html)
            .await?;
        let width = input.width.unwrap_or(COLUMN.into());
        let shot = PageShot {
            html: page.document(),
            width: between(width, PREVIEW_WIDTHS),
            scale: 1.0,
            max_height: MAX_HEIGHT,
            transparent: false,
            limit: PREVIEW_LIMIT,
            install: true,
        };
        let picture = self.mcp.host.picture(shot).await;
        let picture = picture.map_err(|error| {
            Failure::new(
                vanish_contracts::OrchestratorMcpFailureCode::OrchestrationError,
                error.0,
            )
        })?;
        let mut shown = json!({
            "contentHeight": picture.content_height,
            "capturedHeight": picture.captured_height,
            "consoleMessages": picture.console,
            "width": picture.width,
            "screenshot": {
                "mimeType": "image/png",
                "width": picture.width,
                "height": picture.captured_height,
            },
        });
        if !page.missing.is_empty() {
            shown["missingImages"] = json!(page.missing);
        }
        Ok(BrowserAnswer {
            content: vec![
                json!({"type": "text", "text": shown.to_string()}),
                json!({
                    "type": "image",
                    "data": STANDARD.encode(&picture.png),
                    "mimeType": "image/png",
                }),
            ],
            structured: Some(shown),
            is_error: false,
        })
    }

    /// A still picture of the page as it lies in the chat, for a row of this width.
    async fn picture_in_chat(&self, page: &Page, width: u32) -> Option<PagePicture> {
        let shot = PageShot {
            html: page.in_chat(),
            width,
            scale: 2.0,
            max_height: MAX_HEIGHT,
            transparent: true,
            limit: PICTURE_LIMIT,
            install: false,
        };
        let picture = self.mcp.host.picture(shot).await;
        picture
            .inspect_err(|error| tracing::warn!(%error, width, "a page is shown without a picture"))
            .ok()
    }

    pub(super) async fn render_page(&self, input: RenderInput) -> super::Answer {
        let caller = self.live_chat().await?;
        let title = input.title.trim();
        if input.title.is_empty() || input.title.encode_utf16().count() > TITLE_LIMIT {
            return Err(Failure::invalid(format!(
                "title must have 1 to {TITLE_LIMIT} characters."
            ))
            .into());
        }
        let page = self
            .page(caller.runtime_mode, input.path, input.html)
            .await?;
        if !page.missing.is_empty() {
            return Err(Failure::from(PageError::ImagesNotFound(page.missing)).into());
        }
        let (wide, narrow) = tokio::join!(
            self.picture_in_chat(&page, COLUMN),
            self.picture_in_chat(&page, PHONE),
        );
        let pictures: Vec<PagePicture> = [wide, narrow].into_iter().flatten().collect();
        let sizes: Vec<(u32, u32)> = pictures
            .iter()
            .map(|picture| (picture.width, picture.captured_height))
            .collect();
        let height = sizes.first().map_or(HEIGHT, |(_, height)| *height);
        // Everything is stored at once and last: a call given up before leaves nothing behind.
        let mut files = vec![("html", page.document().into_bytes())];
        files.extend(pictures.into_iter().map(|picture| ("png", picture.png)));
        let stored = self.mcp.assets.store(&caller.id, files).await;
        let stored = stored.map_err(|error| {
            tracing::error!(%error, "a page could not be saved");
            Failure::new(
                vanish_contracts::OrchestratorMcpFailureCode::OrchestrationError,
                "The HTML render could not be saved.",
            )
        })?;
        let mut stored = stored.into_iter();
        let mut shown = json!({
            "attachmentId": stored.next(),
            "title": if title.is_empty() { "HTML" } else { title },
            "height": height.clamp(HEIGHTS.0, HEIGHTS.1),
        });
        let pictures: Vec<Value> = stored
            .zip(sizes)
            .map(|(id, (width, height))| {
                json!({"attachmentId": id, "width": width, "height": height})
            })
            .collect();
        if !pictures.is_empty() {
            shown["pictures"] = json!(pictures);
        }
        Ok(json!({
            "htmlRender": shown,
            "message": "Shown to the reader above your reply. Don't mention or describe the page; reply with only what it doesn't already say.",
        }))
    }
}
