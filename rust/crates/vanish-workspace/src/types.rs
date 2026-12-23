//! The wire shapes of this crate, from `vanish-contracts`, and what a search takes.

use serde::Deserialize;

pub use vanish_contracts::{
    FilesystemBrowseEntry as BrowseEntry, FilesystemBrowseResult as Browse,
    FilesystemEntryMetadata as FileMetadata, FilesystemEntryMetadataKind as MetadataKind,
    ProjectContentMatch as ContentMatch, ProjectContentMatchRange as MatchRange, ProjectEntry,
    ProjectEntryKind as EntryKind, ProjectIgnoredFile as IgnoredFile,
    ProjectListEntriesResult as Entries, ProjectListIgnoredFilesResult as IgnoredFiles,
    ProjectReadFileResult as FileContents, ProjectSearchContentsResult as ContentMatches,
    ProjectTrackedFolder as TrackedFolder,
};

/// Stops a search: set by the caller when a newer one replaces it or the view closes.
#[derive(Debug, Clone, Default)]
pub struct Cancel(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Where a content search left off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentCursor {
    pub(crate) modified: u32,
    pub(crate) path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentQuery {
    pub query: String,
    pub limit: usize,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

pub(crate) fn entry(path: impl Into<String>, kind: EntryKind) -> ProjectEntry {
    ProjectEntry {
        path: path.into(),
        kind,
        ignored: None,
    }
}
