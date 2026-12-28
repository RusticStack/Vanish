//! A compact desktop carries the exact hashes of the files it omits. Look at those first, so
//! connecting to a machine that has them already takes neither a download nor a cache read.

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

/// Where to find a compact package's index, the bundled local server and its download cache.
#[derive(Debug, Clone)]
pub struct Deployment {
    index: PathBuf,
    program: PathBuf,
    cache: PathBuf,
    downloading: Arc<Mutex<()>>,
}

impl Deployment {
    #[must_use]
    pub fn new(index: PathBuf, program: PathBuf, cache: PathBuf) -> Self {
        Self {
            index,
            program,
            cache,
            downloading: Arc::default(),
        }
    }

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
    path: PathBuf,
    download: Option<&'a Deployment>,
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
        let Some(download) = &self.deployment else {
            let Some(path) = bundled else { return Ok(None) };
            return Ok(Some(Payload {
                sha: hash(&path).await?,
                path,
                download: None,
            }));
        };
        let index = tokio::fs::read_to_string(&download.index)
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
        if let Some(path) = bundled {
            if hash(&path).await? != sha {
                return Err(SshError::MissingServerBinary(format!(
                    "The file {} does not match this app's checksum.",
                    path.display()
                )));
            }
            return Ok(Some(Payload {
                sha: sha.to_owned(),
                path,
                download: None,
            }));
        }
        let path = download
            .cache
            .join(version)
            .join(platform)
            .join("Vanish/server")
            .join(platform)
            .join(name);
        Ok(Some(Payload {
            sha: sha.to_owned(),
            path,
            download: Some(download),
        }))
    }
}

impl Payload<'_> {
    pub(crate) async fn ready(
        &self,
        version: &str,
        platform: Platform,
    ) -> Result<PathBuf, SshError> {
        if let Some(download) = self.download {
            // Two hosts may need the same server at once. Check again once the first is done.
            let _alone = download.downloading.lock().await;
            if !hash(&self.path).await.is_ok_and(|sha| sha == self.sha) {
                download.fetch(version, platform.folder()).await?;
                if hash(&self.path).await? != self.sha {
                    return Err(SshError::MissingServerBinary(format!(
                        "The downloaded file {} does not match this app's checksum.",
                        self.path.display()
                    )));
                }
            }
        }
        Ok(self.path.clone())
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
