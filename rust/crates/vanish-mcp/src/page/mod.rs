//! The HTML pages agents show in a chat: what of one is taken, and what Vanish adds to it.

mod heights;
mod images;
mod tags;
mod theme;

use std::path::Path;

use vanish_workspace::paths::{is_absolute, is_network_path};

use crate::error::Failure;

const MIB: u64 = 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 10 * MIB;
const MAX_PAGE_BYTES: u64 = 25 * MIB;

/// Rounded up, so that a size just over a limit never reads as the limit.
fn mib(bytes: u64) -> String {
    let tenths = (bytes * 10).div_ceil(MIB);
    format!("{}.{} MiB", tenths / 10, tenths % 10)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PageError {
    #[error(
        "{0} is not a readable HTML document. Pass an absolute path to a regular .html file that starts with <!doctype html> or <html>, or pass html instead."
    )]
    NotAPage(String),
    #[error(
        "{0} does not exist. Write the file first or fix the path, or pass html instead."
    )]
    NotFound(String),
    #[error("{0} is {size}; a page must be at most {limit}.", size = mib(*.1), limit = mib(MAX_PAGE_BYTES))]
    FileTooLarge(String, u64),
    #[error(
        "These local images could not be read: {}. Use absolute paths to existing image files, or remove them.",
        .0.join(", ")
    )]
    ImagesNotFound(Vec<String>),
    #[error(
        "Embed these images as data: URIs instead of local paths: {}. Only full-access threads may pass a local image path.",
        .0.join(", ")
    )]
    LocalImagesDenied(Vec<String>),
    #[error("{0} is {size}; each local image must be at most {limit}.", size = mib(*.1), limit = mib(MAX_IMAGE_BYTES))]
    ImageTooLarge(String, u64),
    #[error(
        "With its images inlined the page is {size}; the limit is {limit}. Use smaller images.",
        size = mib(*.0), limit = mib(MAX_PAGE_BYTES)
    )]
    TooLarge(u64),
    #[error(
        "The page uses a viewport height unit ({0}). The frame grows to fit the page, so a size that follows the viewport makes it grow again and again. Let content set the height, or use fixed pixel heights."
    )]
    ViewportHeight(String),
}

impl From<PageError> for Failure {
    fn from(error: PageError) -> Self {
        let text = error.to_string();
        match error {
            PageError::LocalImagesDenied(_) => Self::denied(text),
            _ => Self::invalid(text),
        }
    }
}

/// A page with its local images in it.
#[derive(Debug, PartialEq, Eq)]
pub struct Page {
    html: String,
    entry: theme::Entry,
    /// The local images that could not be read.
    pub missing: Vec<String>,
}

impl Page {
    /// Reads files: for a thread that may work blocking.
    ///
    /// # Errors
    /// What the agent has to change in its page.
    pub fn new(html: &str, local_images: bool) -> Result<Self, PageError> {
        heights::check(html)?;
        let mut entry = theme::Entry::of(html);
        let (html, missing) = images::inline(html, local_images, &mut entry.at)?;
        Ok(Self {
            html,
            entry,
            missing,
        })
    }

    /// The page as it opens on its own.
    pub fn document(&self) -> String {
        self.entry.dress(&self.html, true)
    }

    /// The page as it lies on the background of the chat.
    pub fn in_chat(&self) -> String {
        self.entry.dress(&self.html, false)
    }
}

/// The text of a page's file.
///
/// # Errors
/// When there is no such page.
pub fn read(path: &str) -> Result<String, PageError> {
    let not_a_page = || PageError::NotAPage(path.to_owned());
    let mut files = images::files_of(path);
    files.retain(|file| is_absolute(file) && !is_network_path(file));
    let first = files.first().ok_or_else(not_a_page)?;
    let file = files.iter().find(|file| Path::new(file).exists());
    let Some(file) = file else {
        return Err(PageError::NotFound(first.clone()));
    };
    let kind = Path::new(file).extension().unwrap_or_default();
    if !kind.eq_ignore_ascii_case("html") && !kind.eq_ignore_ascii_case("htm") {
        return Err(not_a_page());
    }
    let bytes = match images::bytes_of(file, MAX_PAGE_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            let size = std::fs::metadata(file).map_or(MAX_PAGE_BYTES + 1, |file| file.len());
            return Err(PageError::FileTooLarge(path.to_owned(), size));
        }
        Err(_) => return Err(not_a_page()),
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    // Like the images, a page is known by what it holds: a renamed key does not start like one.
    if !theme::starts_like_a_page(text) {
        return Err(not_a_page());
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests;
