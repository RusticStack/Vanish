//! Resolve the same address as git-lfs before running it. Raw settings never leave this module.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use super::{READ, confirmation_error};
use crate::git::{EnvChanges, chomp};
use crate::homes::{self, Homes};
use crate::status::exec::Call;
use crate::{CommitDriver, Git, GitCommandError};

/// A display address and, only outside both homes, a value the caller can return after asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub address: String,
    pub confirmation: Option<String>,
}

pub(super) struct Target {
    pub(super) endpoint: Endpoint,
    value: String,
}

#[derive(Clone, Copy)]
pub(super) enum Check<'a> {
    Panel(&'a Homes),
    Files,
    Push(Option<&'a str>),
}

pub(super) struct Plan {
    pub(super) git_push_remote: Option<String>,
    check_submodules: bool,
    pub(super) root: PathBuf,
    pub(super) primary: Option<String>,
    pub(super) download: Option<Target>,
    pub(super) upload: Option<Target>,
}

fn invalid(cwd: &Path) -> GitCommandError {
    GitCommandError::new(
        READ,
        cwd,
        "Could not verify the Git LFS address. Check .lfsconfig and Git’s LFS URL settings.",
    )
}

async fn config(
    git: &Git,
    cwd: &Path,
    source: Option<(&str, &str)>,
    cancel: &CancellationToken,
) -> Result<String, GitCommandError> {
    let mut args = vec!["config", "--null"];
    if let Some((flag, value)) = source {
        // A checkout must not direct a local inspection to an arbitrary include file.
        args.extend([
            "--no-includes",
            flag,
            value,
            "--get-regexp",
            r"^(lfs\.((push)?url|gitprotocol)|remote\..+\.lfsurl|include(if\..+)?\.path)$",
        ]);
    } else {
        args.extend(["--includes", "--get-regexp",
            r"^(vanish\.(primaryremote|mirrorremote)|lfs\.((push)?url|gitprotocol)|remote\..+\.lfs(push)?url|url\..+\.(push)?insteadof|branch\..+\.(push)?remote|remote\.pushdefault|push\.recursesubmodules|submodule\.recurse)$"]);
    }
    let out = Call::new(READ, cwd, args)
        .env_remove("GIT_CONFIG")
        .env("GIT_NO_LAZY_FETCH", "1")
        .allow_failure()
        .run(git, cancel)
        .await?;
    if !matches!(out.exit_code, 0 | 1)
        || out.stdout_invalid_utf8
        || out
            .stdout
            .split_terminator('\0')
            .any(|entry| entry.starts_with("include"))
    {
        return Err(invalid(cwd));
    }
    Ok(out.stdout)
}

// git-lfs picks one .lfsconfig: the worktree, then the index, then the last commit.
async fn project_config(
    git: &Git,
    root: &Path,
    cancel: &CancellationToken,
) -> Result<String, GitCommandError> {
    match tokio::fs::symlink_metadata(root.join(".lfsconfig")).await {
        Ok(info) if info.is_file() => {
            return config(git, root, Some(("--file", ".lfsconfig")), cancel).await;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err(invalid(root)),
    }
    let blobs = Call::new(READ, root, ["cat-file", "--batch-check"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdin(b":.lfsconfig\nHEAD:.lfsconfig\n".to_vec())
        .stdout(git, cancel)
        .await?;
    for line in blobs.lines() {
        if line.ends_with(" missing") {
            continue;
        }
        let Some((oid, _)) = line.split_once(" blob ") else {
            return Err(invalid(root));
        };
        return config(git, root, Some(("--blob", oid)), cancel).await;
    }
    Ok(String::new())
}

type Settings<'a> = [(&'a str, &'a str)];

fn setting<'a>(settings: &Settings<'a>, key: &str) -> Option<&'a str> {
    settings
        .iter()
        .rev()
        .find_map(|&(k, v)| (k == key).then_some(v))
}

async fn configured_push(
    git: &Git,
    root: &Path,
    settings: &Settings<'_>,
    show_git_default: bool,
    cancel: &CancellationToken,
) -> Result<Option<String>, GitCommandError> {
    let head = Call::new(READ, root, ["symbolic-ref", "--quiet", "HEAD"])
        .allow_failure()
        .run(git, cancel)
        .await?;
    let branch = crate::push::branch_from_head_ref(&head.stdout).unwrap_or_default();
    // The panel compares an explicit choice with Git's own default. Otherwise review
    // the actual publication, since a topic's upstream can be just its comparison base.
    if !show_git_default && !branch.is_empty() {
        return CommitDriver::new(git.clone())
            .publication_remote(root, branch, cancel)
            .await
            .map_err(|_| invalid(root));
    }
    Ok(setting(settings, &format!("branch.{branch}.pushremote"))
        .or_else(|| setting(settings, "remote.pushdefault"))
        .or_else(|| setting(settings, &format!("branch.{branch}.remote")))
        .filter(|remote| !remote.is_empty() && *remote != ".")
        .map(str::to_owned))
}

// Git LFS applies pushInsteadOf first for uploads, then insteadOf. Each uses the
// longest matching prefix, including for a URL explicitly supplied in .lfsconfig.
fn rewritten(settings: &Settings<'_>, value: &str, upload: bool) -> Option<String> {
    for suffix in [".pushinsteadof", ".insteadof"] {
        if !upload && suffix == ".pushinsteadof" {
            continue;
        }
        let mut best = None;
        for &(key, prefix) in settings {
            let Some(base) = key
                .strip_prefix("url.")
                .and_then(|k| k.strip_suffix(suffix))
            else {
                continue;
            };
            if prefix.is_empty() || !value.starts_with(prefix) {
                continue;
            }
            match best {
                Some((size, old)) if size == prefix.len() && old != base => return None,
                Some((size, _)) if size >= prefix.len() => {}
                _ => best = Some((prefix.len(), base)),
            }
        }
        if let Some((len, base)) = best {
            return Some(format!("{base}{}", &value[len..]));
        }
    }
    Some(value.to_owned())
}

fn target(
    settings: &Settings<'_>,
    homes: &Homes,
    remote: &str,
    upload: bool,
) -> Result<Option<Target>, ()> {
    let get = |key: &str| setting(settings, key);
    let global_push = if upload { get("lfs.pushurl") } else { None };
    let remote_push = if upload {
        get(&format!("remote.{remote}.lfspushurl"))
    } else {
        None
    };
    let value = global_push
        .or_else(|| get("lfs.url"))
        .or(remote_push)
        .or_else(|| get(&format!("remote.{remote}.lfsurl")));
    let Some(value) = value else { return Ok(None) };
    let effective = rewritten(settings, value, upload).ok_or(())?;
    if effective.contains(char::is_control) || effective.contains('\\') {
        return Err(());
    }
    let (address, trusted) = if let Some(host) = homes::host(&effective) {
        let trusted = [homes.primary_name(), homes.mirror.as_deref()]
            .into_iter()
            .flatten()
            .filter_map(|name| homes.remote(name))
            .any(|home| home.host.as_deref() == Some(host.as_str()));
        (homes::display_url(&effective).ok_or(())?, trusted)
    } else {
        // A local file transport needs no network. Do not treat UNC shares as local.
        let mut url = url::Url::parse(&effective).map_err(|_| ())?;
        if url.scheme() != "file" || url.host().is_some() || url.path().starts_with("//") {
            return Err(());
        }
        url.set_query(None);
        url.set_fragment(None);
        (url.to_string(), true)
    };
    let confirmation = (!trusted).then(|| {
        // Even a query or login change, absent from the display address, invalidates the answer.
        let mut hash = Sha256::new();
        for part in [
            if upload { "push" } else { "pull" },
            remote,
            value,
            &effective,
        ] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    });
    Ok(Some(Target {
        endpoint: Endpoint {
            address,
            confirmation,
        },
        value: value.to_owned(),
    }))
}

async fn checkout(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<(PathBuf, String), GitCommandError> {
    let top = Call::new(READ, cwd, ["rev-parse", "--show-toplevel"]);
    let (top, overrides) = tokio::try_join!(top.run(git, cancel), config(git, cwd, None, cancel),)?;
    if top.stdout_invalid_utf8 || top.stdout.is_empty() {
        return Err(invalid(cwd));
    }
    Ok((PathBuf::from(chomp(&top.stdout)), overrides))
}

impl Plan {
    /// Settings errors must not hide the remote picker, including outside a worktree.
    pub(super) async fn for_panel(
        git: &Git,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<(Homes, Result<Self, GitCommandError>), GitCommandError> {
        let checkout = checkout(git, cwd, cancel).await;
        let config = checkout.as_ref().ok().map(|(_, text)| text.as_str());
        let homes = homes::read_with_config(git, cwd, config, cancel).await?;
        let plan = match checkout {
            Ok((root, overrides)) => {
                Self::resolve(git, cwd, root, overrides, Check::Panel(&homes), cancel).await
            }
            Err(error) => Err(error),
        };
        Ok((homes, plan))
    }

    pub(super) async fn read(
        git: &Git,
        cwd: &Path,
        check: Check<'_>,
        cancel: &CancellationToken,
    ) -> Result<Self, GitCommandError> {
        let (root, overrides) = checkout(git, cwd, cancel).await?;
        Self::resolve(git, cwd, root, overrides, check, cancel).await
    }

    async fn resolve(
        git: &Git,
        cwd: &Path,
        root: PathBuf,
        overrides: String,
        check: Check<'_>,
        cancel: &CancellationToken,
    ) -> Result<Self, GitCommandError> {
        let mut project = project_config(git, &root, cancel).await?;
        // Git settings take precedence for the same key. Global LFS addresses then take
        // precedence over remote-specific ones, even on a branch tracking another remote.
        project.push_str(&overrides);
        let settings: Vec<_> = project
            .split_terminator('\0')
            .map(|entry| entry.split_once('\n').unwrap_or((entry, "")))
            .collect();
        if settings
            .iter()
            .any(|&(key, value)| key == "lfs.gitprotocol" && !matches!(value, "https" | "http"))
        {
            return Err(invalid(cwd));
        }
        // A pre-push check approves only this checkout. Git can otherwise
        // run another push (and its LFS hook) in a changed submodule.
        let recursive = setting(&settings, "push.recursesubmodules");
        if matches!(check, Check::Push(_))
            && recursive.is_some_and(|mode| mode.eq_ignore_ascii_case("only"))
        {
            return Err(GitCommandError::new(
                READ,
                cwd,
                "Git is set to push only submodules. Push them separately and change push.recurseSubmodules before pushing this repository.",
            ));
        }
        let check_submodules = recursive
            .or_else(|| setting(&settings, "submodule.recurse"))
            .is_some_and(|mode| {
                !matches!(
                    mode.to_ascii_lowercase().as_str(),
                    "no" | "false" | "0" | "off"
                )
            });
        let overrides_lfs = settings.iter().any(|(key, _)| {
            key.starts_with("lfs.") || key.ends_with("lfsurl") || key.ends_with("lfspushurl")
        });
        // Most pushes have no alternate endpoint. They need neither a second
        // remote listing nor a scan of files in the checkout.
        if matches!(check, Check::Push(_)) && !overrides_lfs {
            return Ok(Self {
                root,
                git_push_remote: None,
                check_submodules,
                primary: None,
                download: None,
                upload: None,
            });
        }
        let loaded;
        let homes = if let Check::Panel(current) = check {
            current
        } else {
            loaded = homes::read(git, cwd, cancel).await?;
            &loaded
        };
        let primary = homes.primary_name();
        let push_remote = match check {
            Check::Push(name) => name,
            _ => None,
        };
        let show_choice = matches!(check, Check::Panel(_)) && homes.primary.is_some();
        let configured = if show_choice
            || (push_remote.is_none()
                && homes.primary.is_none()
                && homes.remotes.len() > 1
                && overrides_lfs)
        {
            configured_push(git, &root, &settings, show_choice, cancel).await?
        } else {
            None
        };
        let git_push_remote = if show_choice {
            configured
                .as_deref()
                .or_else(|| homes::default_remote(homes.remotes.iter().map(|r| r.name.as_str())))
                .filter(|name| homes.remote(name).is_some())
                .map(str::to_owned)
        } else {
            None
        };
        let push_remote = push_remote
            .or(homes.primary.as_deref())
            .or(configured.as_deref());
        let download = target(&settings, homes, primary.unwrap_or("origin"), false)
            .map_err(|()| invalid(cwd))?;
        let upload = target(
            &settings,
            homes,
            push_remote.or(primary).unwrap_or("origin"),
            true,
        )
        .map_err(|()| invalid(cwd))?;
        Ok(Self {
            root,
            primary: primary.map(str::to_owned),
            git_push_remote,
            check_submodules,
            download,
            upload,
        })
    }

    pub(super) fn environment(
        &self,
        git: &Git,
        upload: bool,
        confirmed: Option<&str>,
    ) -> Result<EnvChanges, GitCommandError> {
        let target = if upload { &self.upload } else { &self.download };
        let required = target
            .as_ref()
            .and_then(|t| t.endpoint.confirmation.as_deref());
        if confirmed != required {
            return Err(confirmation_error(&self.root));
        }
        let mut entries = vec![
            ("lfs.remote.autodetect", OsStr::new("false")),
            ("lfs.remote.searchall", OsStr::new("false")),
        ];
        if upload {
            entries.push((
                "push.recurseSubmodules",
                OsStr::new(if self.check_submodules { "check" } else { "no" }),
            ));
        }
        if let Some(target) = target {
            // Pin the reviewed value in the child's Git config. Never put it in argv.
            let key = if upload { "lfs.pushurl" } else { "lfs.url" };
            entries.push((key, OsStr::new(&target.value)));
        }
        let mut env = git.config_env(&[], &entries);
        env.push(("GIT_CONFIG".into(), None));
        Ok(env)
    }
}
