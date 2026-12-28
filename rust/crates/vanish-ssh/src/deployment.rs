//! A packaged desktop carries the expected hashes. Read the actual server or worker only
//! when the host needs it, and verify it before sending.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::process::{Guard, Tail};
use crate::ssh::drain;
use crate::{Platform, ServerBinaries, SshError, SshOptions};

/// The desktop's checksums and, for compact installs, how to get files it omits.
#[derive(Debug, Clone)]
pub struct Deployment {
    index: PathBuf,
    download: Option<Arc<Download>>,
}

#[derive(Debug)]
struct Download {
    program: PathBuf,
    cache: PathBuf,
    downloading: Mutex<()>,
}

impl Deployment {
    #[must_use]
    pub fn new(index: PathBuf, program: PathBuf, cache: PathBuf) -> Self {
        Self {
            index,
            download: Some(Arc::new(Download {
                program,
                cache,
                downloading: Mutex::default(),
            })),
        }
    }

    #[must_use]
    pub fn offline(index: PathBuf) -> Self {
        Self {
            index,
            download: None,
        }
    }
}

impl Download {
    async fn fetch(&self, version: &str, platform: &str) -> Result<(), SshError> {
        let mut command = Command::new(&self.program);
        command
            .arg("deployment")
            .arg(&self.cache)
            .args([version, platform])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let failed = |error: std::io::Error| SshError::MissingServerBinary(error.to_string());
        let mut child = Guard::spawn(&mut command).map_err(failed)?;
        let stderr = child.child().and_then(|child| child.stderr.take());
        let mut error = Tail::default();
        let work = async {
            let ((), code) = tokio::join!(drain(stderr, &mut error), child.wait());
            code
        };
        let code = tokio::time::timeout(Duration::from_secs(900), work)
            .await
            .map_err(|_| {
                SshError::MissingServerBinary("The server download timed out.".to_owned())
            })?
            .map_err(failed)?;
        if code != Some(0) {
            return Err(SshError::MissingServerBinary(format!(
                "Could not download Vanish {version} for {platform}. {} Try again or install the offline bundle.",
                error.text().trim()
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Part {
    Server,
    Claude,
}

pub(crate) struct Payload<'a> {
    pub(crate) sha: String,
    source: Source<'a>,
}

enum Source<'a> {
    Unpinned(PathBuf),
    Bundled(PathBuf),
    Cache(PathBuf, &'a Download),
    Missing,
}

impl Platform {
    fn folder(self) -> &'static str {
        match self {
            Self::LinuxX64 => "linux-x64",
            Self::LinuxArm64 => "linux-arm64",
        }
    }
}

impl SshOptions {
    pub(crate) async fn payload(
        &self,
        binaries: &ServerBinaries,
        platform: Platform,
        part: Part,
    ) -> Result<Option<Payload<'_>>, SshError> {
        let bundled = match platform {
            Platform::LinuxX64 => &binaries.linux_x64,
            Platform::LinuxArm64 => &binaries.linux_arm64,
        };
        let bundled = bundled
            .as_ref()
            .map(|program| match part {
                Part::Server => program.clone(),
                Part::Claude => program.with_file_name("claude.tar.zst"),
            })
            .filter(|path| matches!(part, Part::Server) || path.is_file());
        let Some(deployment) = &self.deployment else {
            let Some(path) = bundled else { return Ok(None) };
            return Ok(Some(Payload {
                sha: hash(&path).await?,
                source: Source::Unpinned(path),
            }));
        };
        let index = tokio::fs::read_to_string(&deployment.index)
            .await
            .map_err(|error| SshError::local("Cannot read the server checksums", &error))?;
        let version = &binaries.version;
        let platform = platform.folder();
        let prefix = format!("{version} {platform} ");
        let pins = index
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.split_once(' '));
        let valid = |sha: &str| sha.len() == 64 && sha.bytes().all(|byte| byte.is_ascii_hexdigit());
        let Some((server, worker)) = pins.filter(|(server, worker)| valid(server) && valid(worker))
        else {
            return Err(SshError::MissingServerBinary(format!(
                "This app has no checksum for Vanish {version} on {platform}. Install the offline bundle."
            )));
        };
        let (name, sha) = match part {
            Part::Server => ("vanish", server),
            Part::Claude => ("claude.tar.zst", worker),
        };
        let source = if let Some(path) = bundled {
            Source::Bundled(path)
        } else if let Some(download) = deployment.download.as_deref() {
            let path = download
                .cache
                .join(version)
                .join(platform)
                .join("Vanish/server")
                .join(platform)
                .join(name);
            Source::Cache(path, download)
        } else {
            Source::Missing
        };
        Ok(Some(Payload {
            sha: sha.to_owned(),
            source,
        }))
    }
}

impl Payload<'_> {
    pub(crate) async fn ready(
        &self,
        version: &str,
        platform: Platform,
    ) -> Result<PathBuf, SshError> {
        match &self.source {
            Source::Unpinned(path) => Ok(path.clone()),
            Source::Bundled(path) => self.verified(path).await,
            Source::Cache(path, download) => {
                // Two hosts may need the same server at once. Check again once the first is done.
                let _alone = download.downloading.lock().await;
                if hash(path).await.is_ok_and(|sha| sha == self.sha) {
                    return Ok(path.clone());
                }
                download.fetch(version, platform.folder()).await?;
                self.verified(path).await
            }
            Source::Missing => Err(SshError::MissingServerBinary(format!(
                "The offline bundle is missing files for Vanish {version} on {}.",
                platform.folder()
            ))),
        }
    }

    async fn verified(&self, path: &Path) -> Result<PathBuf, SshError> {
        if hash(path).await? != self.sha {
            return Err(SshError::MissingServerBinary(format!(
                "The file {} does not match this app's checksum.",
                path.display()
            )));
        }
        Ok(path.to_owned())
    }
}

async fn hash(path: &Path) -> Result<String, SshError> {
    let failed = |error: std::io::Error| {
        SshError::local(&format!("Failed to read {}", path.display()), &error)
    };
    let mut file = tokio::fs::File::open(path).await.map_err(failed)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        match file.read(&mut buffer).await.map_err(failed)? {
            0 => break,
            length => digest.update(&buffer[..length]),
        }
    }
    Ok(digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}
