//! The remotes shown for a checkout and the actions available on its last comparison.

use vanish_contracts::{
    GitDownloadLargeFilesInput, GitHomes, GitMirrorBranch, GitMirrorComparison,
    GitMirrorState as State, GitRescueMirrorInput, GitSetHomesInput,
};

/// What a Git panel shows even before its details are opened.
#[derive(Debug, PartialEq, Eq)]
pub struct Summary {
    pub show: bool,
    pub primary: Option<String>,
    pub mirror: Option<String>,
    pub warning: Option<String>,
    pub missing: Option<String>,
    pub blocked: Option<&'static str>,
}

#[must_use]
pub fn label(name: &str, host: Option<&str>) -> String {
    match host {
        Some(host) if !host.is_empty() => format!("{name} · {host}"),
        _ => name.to_owned(),
    }
}

#[must_use]
pub fn summary(homes: &GitHomes) -> Summary {
    let remote = |name: &String| {
        homes.remotes.iter().find(|r| r.name == *name).map_or_else(
            || format!("{name} (missing)"),
            |r| label(name, r.host.as_deref()),
        )
    };
    let warning = match (
        homes.chosen_primary.as_deref(),
        homes.git_push_remote.as_deref(),
    ) {
        _ if homes.primary.is_none()
            && (homes.chosen_primary.is_some() || homes.mirror.is_some()) =>
        {
            Some("The saved remotes are unavailable. Choose them again or use Git defaults.".into())
        }
        (Some(primary), Some(git)) if primary != git => Some(format!(
            "Vanish pushes to {primary}. Git would push to {git}."
        )),
        _ => None,
    };
    let files = homes.large_files.as_ref();
    let missing = files.filter(|files| files.missing_files != 0).map(|files| {
        let count = files.missing_files;
        let noun = if count == 1 { "file" } else { "files" };
        format!(
            "{count} large {noun} missing · {}",
            crate::panel::machine::bytes(files.missing_bytes)
        )
    });
    let blocked = if missing.is_none() {
        None
    } else if files.is_some_and(|files| !files.installed) {
        Some("Install Git LFS on the computer with this checkout.")
    } else if homes.primary.is_none() {
        Some("Choose a primary remote to download large files.")
    } else {
        None
    };
    Summary {
        show: homes.remotes.len() > 1
            || homes.chosen_primary.is_some()
            || homes.mirror.is_some()
            || missing.is_some()
            || homes.large_files_error.is_some()
            || files.is_some_and(|files| files.download.is_some() || files.upload.is_some()),
        primary: homes
            .primary
            .as_ref()
            .or(homes.chosen_primary.as_ref())
            .map(remote),
        mirror: homes.mirror.as_ref().map(remote),
        warning,
        missing,
        blocked,
    }
}

/// A mirror cannot be selected without a distinct, explicit primary.
pub fn choose(
    homes: &GitHomes,
    cwd: String,
    primary: String,
    mirror: String,
) -> Result<GitSetHomesInput, String> {
    let primary = (!primary.is_empty()).then_some(primary);
    let mirror = (!mirror.is_empty()).then_some(mirror);
    if mirror.is_some() && (primary.is_none() || primary == mirror)
        || primary
            .iter()
            .chain(&mirror)
            .any(|name| !homes.remotes.iter().any(|r| r.name == *name))
    {
        return Err("Choose a primary remote and a different mirror, or use Git defaults.".into());
    }
    Ok(GitSetHomesInput {
        cwd,
        primary,
        mirror,
    })
}

/// A comparison applies only to the same explicit pair of remotes.
#[must_use]
pub fn pair(homes: &GitHomes) -> Option<(&str, &str)> {
    let primary = homes.primary.as_deref()?;
    let mirror = homes.mirror.as_deref()?;
    (homes.chosen_primary.as_deref() == Some(primary) && mirror != primary)
        .then_some((primary, mirror))
}

#[must_use]
pub fn headline(state: State, catching_up: bool) -> (&'static str, bool) {
    match state {
        State::InSync => ("In sync", false),
        State::Behind if catching_up => ("Mirror is catching up", false),
        State::Behind => ("Mirror is behind", true),
        State::Own => ("Mirror has commits of its own", true),
        State::Unknown => ("Could not compare", true),
    }
}

/// No timer is needed when there is no lag to explain.
#[must_use]
pub fn grace(answer: &GitMirrorComparison) -> u64 {
    if answer.grace_ms == 0 {
        return 0;
    }
    if answer.state == State::Behind
        || answer
            .branches
            .iter()
            .any(|branch| branch.state == State::Behind)
    {
        answer.grace_ms
    } else {
        0
    }
}

#[must_use]
pub fn detail(answer: &GitMirrorComparison) -> Option<String> {
    if answer.state != State::Own {
        return answer.reason.clone();
    }
    let warning = "The next sync will remove commits found only on the mirror. Keep them on a new local branch first.";
    Some(match &answer.reason {
        Some(why) => format!("{warning} {why}"),
        None => warning.into(),
    })
}

#[must_use]
pub fn branch_label(branch: &GitMirrorBranch, catching_up: bool) -> &'static str {
    match branch.state {
        State::InSync => "In sync",
        State::Behind if catching_up => "Catching up",
        State::Behind => "Behind",
        State::Own => "Only on mirror",
        State::Unknown => "History unknown",
    }
}

/// The object to preserve, never a later value of the same branch.
#[must_use]
pub fn rescuable(branch: &GitMirrorBranch) -> Option<&str> {
    if !matches!(branch.state, State::Own | State::Unknown) {
        return None;
    }
    branch.mirror_oid.as_deref().filter(|oid| !oid.is_empty())
}

pub fn rescue(
    cwd: String,
    comparison: &GitMirrorComparison,
    index: usize,
    local: String,
) -> Result<GitRescueMirrorInput, String> {
    let branch = comparison
        .branches
        .get(index)
        .ok_or("Refresh the mirror comparison.")?;
    let oid = rescuable(branch).ok_or("This branch has no mirror commit to keep.")?;
    if local.trim().is_empty() {
        return Err("Name the new local branch.".into());
    }
    Ok(GitRescueMirrorInput {
        cwd,
        mirror: comparison.mirror.clone(),
        branch: branch.name.clone(),
        oid: oid.to_owned(),
        local,
    })
}

/// An approval belongs only to the download endpoint on the reviewed snapshot.
pub fn download(
    homes: &GitHomes,
    cwd: String,
    approved: bool,
) -> Result<GitDownloadLargeFilesInput, String> {
    let state = summary(homes);
    if let Some(reason) = state.blocked {
        return Err(reason.to_owned());
    }
    if state.missing.is_none() {
        return Err("No large files are missing.".into());
    }
    let target = homes
        .large_files
        .as_ref()
        .and_then(|files| files.download.as_ref());
    let confirmation = target.and_then(|endpoint| endpoint.confirmation.clone());
    if approved != confirmation.is_some() {
        return Err("Refresh and confirm the Git LFS download address.".into());
    }
    Ok(GitDownloadLargeFilesInput { cwd, confirmation })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanish_contracts::{GitHome, GitLargeFiles, GitLfsEndpoint};

    fn checkout() -> GitHomes {
        GitHomes {
            remotes: vec![GitHome {
                name: "origin".into(),
                host: Some("github.com".into()),
            }],
            primary: Some("origin".into()),
            chosen_primary: None,
            mirror: None,
            git_push_remote: Some("origin".into()),
            large_files: None,
            large_files_error: None,
        }
    }

    #[test]
    fn only_a_chosen_pair_can_be_compared_and_a_deleted_remote_can_be_reset() -> Result<(), String>
    {
        let mut repo = checkout();
        assert!(!summary(&repo).show);
        repo.remotes.push(GitHome {
            name: "work".into(),
            host: Some("git.test:3000".into()),
        });
        assert!(summary(&repo).show);
        assert!(pair(&repo).is_none());
        let select = |first: &str, second: &str| {
            choose(&repo, "a checkout".into(), first.into(), second.into())
        };
        assert!(select("", "origin").is_err());
        assert!(select("origin", "origin").is_err());
        assert!(select("work", "other").is_err());
        let saved = select("work", "origin")?;
        repo.primary = saved.primary.clone();
        repo.chosen_primary = saved.primary;
        repo.mirror = saved.mirror;
        assert_eq!(pair(&repo), Some(("work", "origin")));
        let view = summary(&repo);
        assert_eq!(view.primary.as_deref(), Some("work · git.test:3000"));
        assert_eq!(view.mirror.as_deref(), Some("origin · github.com"));
        assert_eq!(
            view.warning.as_deref(),
            Some("Vanish pushes to work. Git would push to origin.")
        );
        repo.remotes.truncate(1);
        repo.primary = None;
        assert!(pair(&repo).is_none());
        assert_eq!(summary(&repo).primary.as_deref(), Some("work (missing)"));
        let reset = choose(&repo, "a checkout".into(), String::new(), String::new())?;
        assert_eq!((reset.primary, reset.mirror), (None, None));
        Ok(())
    }

    #[test]
    fn grace_softens_only_lag_and_both_at_risk_tips_can_be_kept() -> Result<(), String> {
        let branch = |name: &str, state, oid: &str| GitMirrorBranch {
            name: name.into(),
            state,
            primary_oid: None,
            mirror_oid: Some(oid.repeat(40)),
        };
        let mut answer = GitMirrorComparison {
            primary: "work".into(),
            mirror: "other".into(),
            state: State::Own,
            branches: vec![
                branch("main", State::Behind, "1"),
                branch("extra", State::Own, "2"),
                branch("unknown", State::Unknown, "3"),
            ],
            reason: Some("Shallow clone.".into()),
            last_error: None,
            grace_ms: 500,
        };
        assert_eq!(grace(&answer), 500);
        assert!(headline(State::Own, true).1);
        assert!(headline(State::Unknown, true).1);
        assert!(!headline(State::Behind, true).1);
        assert!(headline(State::Behind, false).1);
        let warning = detail(&answer).ok_or("missing warning")?;
        assert!(warning.contains("next sync") && warning.contains("Shallow clone."));
        let keep = |index| rescue("work tree".into(), &answer, index, "recovered".into());
        assert!(keep(0).is_err());
        assert_eq!(keep(1)?.oid, "2".repeat(40));
        let unknown = keep(2)?;
        assert_eq!(unknown.mirror, "other");
        assert_eq!(unknown.branch, "unknown");
        assert_eq!(unknown.oid, "3".repeat(40));
        assert_eq!(unknown.local, "recovered");
        assert!(keep(3).is_err());
        answer.branches[2].mirror_oid = None;
        assert!(rescuable(&answer.branches[2]).is_none());
        answer.branches.remove(0);
        assert_eq!(grace(&answer), 0);
        Ok(())
    }

    #[test]
    fn download_carries_only_the_reviewed_endpoint_permission() -> Result<(), String> {
        let mut repo = checkout();
        assert!(download(&repo, "api".into(), false).is_err());
        let endpoint = |address: &str| GitLfsEndpoint {
            address: address.into(),
            confirmation: Some(format!("approved {address}")),
        };
        repo.large_files = Some(GitLargeFiles {
            installed: true,
            missing_files: 2,
            missing_bytes: 13_107_200,
            download: Some(endpoint("files.test")),
            upload: Some(endpoint("push.test")),
        });
        assert_eq!(
            summary(&repo).missing.as_deref(),
            Some("2 large files missing · 12.5 MB")
        );
        assert!(download(&repo, "api".into(), false).is_err());
        let input = download(&repo, "api".into(), true)?;
        assert_eq!(input.confirmation.as_deref(), Some("approved files.test"));
        repo.large_files
            .as_mut()
            .and_then(|files| files.download.as_mut())
            .ok_or("download")?
            .confirmation = None;
        assert!(download(&repo, "api".into(), true).is_err());
        assert_eq!(download(&repo, "api".into(), false)?.confirmation, None);
        repo.large_files.as_mut().ok_or("files")?.installed = false;
        assert!(download(&repo, "api".into(), false).is_err());
        Ok(())
    }
}
