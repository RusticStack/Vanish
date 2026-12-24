//! The releases of a repository and the files in them, which are read as they arrive.

use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt as _};
use tokio::process::{Child, ChildStdout};

use crate::api::{GitHub, parse_included, rest_errors};
use crate::error::{Error, Result};
use crate::gh::{self, RunError};

const HOST: &str = "github.com";
/// For the head of an answer, and for each piece of a file.
const PAUSE: Duration = Duration::from_secs(60);
const MAX_HEAD: usize = 64 * 1024;
const PIECE: usize = 64 * 1024;

/// A file of a release, as GitHub describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseFile {
    pub id: u64,
    pub name: String,
    pub size: u64,
    /// In hex, computed by GitHub when the file arrived there.
    pub sha256: Option<String>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    state: Option<String>,
    digest: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    assets: Vec<Asset>,
}

/// The rest of a file, while `gh` receives it.
pub struct FileBytes {
    // Killed with the last use of the bytes.
    _gh: Child,
    out: ChildStdout,
    waiting: Vec<u8>,
    /// What GitHub sent before the wanted part, because it does not do parts.
    skip: u64,
}

impl FileBytes {
    /// The next piece, or none at the end.
    ///
    /// # Errors
    /// When `gh` cannot be read any more or stays silent.
    pub async fn next(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            let mut piece = if self.waiting.is_empty() {
                read(&mut self.out).await?
            } else {
                std::mem::take(&mut self.waiting)
            };
            if piece.is_empty() {
                return Ok(None);
            }
            let skipped = usize::try_from(self.skip)
                .unwrap_or(usize::MAX)
                .min(piece.len());
            self.skip -= skipped as u64;
            piece.drain(..skipped);
            if !piece.is_empty() {
                return Ok(Some(piece));
            }
        }
    }
}

async fn read(from: &mut (impl AsyncRead + Unpin)) -> std::io::Result<Vec<u8>> {
    let mut piece = vec![0; PIECE];
    let read = tokio::time::timeout(PAUSE, from.read(&mut piece));
    let length = read
        .await
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))??;
    piece.truncate(length);
    Ok(piece)
}

/// Where the head of an answer of `gh api --include` ends.
fn end_of_head(bytes: &[u8]) -> Option<usize> {
    let ends =
        |mark: &[u8]| Some(bytes.windows(mark.len()).position(|at| at == mark)? + mark.len());
    match (ends(b"\r\n\r\n"), ends(b"\n\n")) {
        (Some(one), Some(other)) => Some(one.min(other)),
        (one, other) => one.or(other),
    }
}

impl GitHub {
    /// The files of the release with this tag; without one, of the newest release that is neither
    /// a draft nor a prerelease.
    ///
    /// # Errors
    /// [`Error::NotFound`] when there is none, or `gh`'s account cannot see it.
    pub async fn release_files(
        &self,
        repository: &str,
        tag: Option<&str>,
    ) -> Result<Vec<ReleaseFile>> {
        let path = match tag {
            Some(tag) => format!("repos/{repository}/releases/tags/{tag}"),
            None => format!("repos/{repository}/releases/latest"),
        };
        let release: Release =
            serde_json::from_value(self.get(HOST, &path).await?).map_err(|_| Error::Read {
                operation: "release",
            })?;
        let whole = |asset: &Asset| {
            asset
                .state
                .as_deref()
                .is_none_or(|state| state == "uploaded")
        };
        let files = release
            .assets
            .into_iter()
            .filter(whole)
            .map(|asset| ReleaseFile {
                id: asset.id,
                name: asset.name,
                size: asset.size,
                sha256: asset
                    .digest
                    .and_then(|digest| Some(digest.strip_prefix("sha256:")?.to_ascii_lowercase())),
            });
        Ok(files.collect())
    }

    /// The bytes of a file, beginning with the one at `from`.
    ///
    /// # Errors
    /// When GitHub or `gh` refuses before the first byte.
    pub async fn release_file(
        &self,
        repository: &str,
        file: &ReleaseFile,
        from: u64,
    ) -> Result<FileBytes> {
        let host = || HOST.to_owned();
        let request = |detail: String| Error::Request {
            host: host(),
            detail,
        };
        let mut args = ["api", "--hostname", HOST, "--include"]
            .map(str::to_owned)
            .to_vec();
        args.extend([
            "-H".to_owned(),
            "accept: application/octet-stream".to_owned(),
        ]);
        if from > 0 {
            args.extend(["-H".to_owned(), format!("range: bytes={from}-")]);
        }
        args.push(format!("repos/{repository}/releases/assets/{}", file.id));
        let mut child =
            gh::start(&self.shared.gh, args, Stdio::null()).map_err(|error| match error {
                RunError::Missing => Error::CliMissing { host: host() },
                RunError::Failed(detail) => request(detail),
                RunError::Timeout => request("timed out".into()),
            })?;
        let (Some(mut out), Some(mut errors)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(request("gh has no output".into()));
        };
        let mut head = Vec::new();
        let end = loop {
            if let Some(end) = end_of_head(&head) {
                break end;
            }
            let piece = read(&mut out)
                .await
                .map_err(|error| request(error.to_string()))?;
            if piece.is_empty() || head.len() > MAX_HEAD {
                let said = read(&mut errors).await.unwrap_or_default();
                let said = String::from_utf8_lossy(&said).trim().to_owned();
                return Err(if said.contains("gh auth login") {
                    Error::NotSignedIn { host: host() }
                } else {
                    request(said)
                });
            }
            head.extend_from_slice(&piece);
        };
        let mut waiting = head.split_off(end);
        let status =
            parse_included(&String::from_utf8_lossy(&head)).map(|response| response.status);
        let skip = match status {
            Some(206) => 0,
            Some(200) => from,
            Some(401) => return Err(Error::Authentication { host: host() }),
            Some(404) => {
                return Err(Error::NotFound {
                    host: host(),
                    github_errors: Vec::new(),
                });
            }
            status => {
                if waiting.is_empty() {
                    waiting = read(&mut out).await.unwrap_or_default();
                }
                return Err(Error::Response {
                    status: status.unwrap_or_default(),
                    errors: rest_errors(&String::from_utf8_lossy(&waiting)),
                });
            }
        };
        // Nobody else reads what it may say, and a full pipe would stop it.
        tokio::spawn(
            async move { while read(&mut errors).await.is_ok_and(|said| !said.is_empty()) {} },
        );
        Ok(FileBytes {
            _gh: child,
            out,
            waiting,
            skip,
        })
    }
}
