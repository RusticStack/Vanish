//! Explicit Git panel actions. The server never schedules a mirror or LFS check.
use std::path::Path;
use std::sync::Arc;

use vanish_contracts as wire;
use vanish_git::{GitCommandError, homes, lfs, mirrors};

use super::{command_error, refresh, whole};
use crate::server::Server;

fn endpoint(endpoint: lfs::Endpoint) -> wire::GitLfsEndpoint {
    wire::GitLfsEndpoint {
        address: endpoint.address,
        confirmation: endpoint.confirmation,
    }
}

fn large_files(status: lfs::Status) -> wire::GitLargeFiles {
    wire::GitLargeFiles {
        installed: status.installed,
        missing_files: status.missing_files,
        missing_bytes: status.missing_bytes,
        download: status.download.map(endpoint),
        upload: status.upload.map(endpoint),
    }
}

pub(in crate::methods) async fn read(
    server: Arc<Server>,
    input: wire::GitHomeInput,
) -> Result<wire::GitHomes, GitCommandError> {
    let cwd = Path::new(&input.cwd);
    let cancel = server.stop.child_token();
    let git = &server.disk.git;
    let homes = homes::read(git, cwd, &cancel).await?;
    let (large_files, git_push_remote, large_files_error) =
        match lfs::for_panel(git, cwd, &homes, &cancel).await {
            Ok((status, configured)) => (Some(large_files(status)), configured, None),
            Err(error) => (None, None, Some(error.detail)),
        };
    Ok(wire::GitHomes {
        primary: homes.primary_name().map(str::to_owned),
        chosen_primary: homes.primary,
        mirror: homes.mirror,
        remotes: homes
            .remotes
            .into_iter()
            .map(|remote| wire::GitHome {
                name: remote.name,
                host: remote.host,
            })
            .collect(),
        git_push_remote,
        large_files,
        large_files_error,
    })
}

pub(in crate::methods) async fn set(
    server: Arc<Server>,
    input: wire::GitSetHomesInput,
) -> Result<(), GitCommandError> {
    whole(&server, |server, cancel| async move {
        const OPERATION: &str = "GitVcsDriver.setHomes";
        let cwd = Path::new(&input.cwd);
        let driver = &server.disk.driver;
        let _lease = server.source.host.action_lease(&input.cwd).await;
        let common = driver
            .common_dir(cwd, &cancel)
            .await
            .map_err(|error| command_error(OPERATION, &input.cwd, &error))?;
        let result = homes::set(
            driver,
            cwd,
            input.primary.as_deref(),
            input.mirror.as_deref(),
            &cancel,
        )
        .await;
        // A stopped write can leave just the primary. Refresh even on error.
        server.source.control.remotes_changed();
        server.source.host.forget_push(&common);
        server.repositories.remotes_changed(&input.cwd, &common);
        server
            .source
            .broadcaster
            .workflow()
            .invalidate_status(cwd)
            .await;
        refresh(&server, input.cwd.clone());
        result.map_err(|error| command_error(OPERATION, &input.cwd, &error))
    })
    .await
}

fn state(state: mirrors::State) -> wire::GitMirrorState {
    match state {
        mirrors::State::InSync => wire::GitMirrorState::InSync,
        mirrors::State::Behind => wire::GitMirrorState::Behind,
        mirrors::State::Own => wire::GitMirrorState::Own,
        mirrors::State::Unknown => wire::GitMirrorState::Unknown,
    }
}

pub(in crate::methods) async fn compare(
    server: Arc<Server>,
    input: wire::GitHomeInput,
) -> Result<wire::GitMirrorComparison, GitCommandError> {
    const OPERATION: &str = "GitVcsDriver.compareMirror";
    let cwd = Path::new(&input.cwd);
    let git = &server.disk.git;
    let cancel = server.stop.child_token();
    let homes = homes::read(git, cwd, &cancel).await?;
    let changed = || {
        GitCommandError::new(
            OPERATION,
            cwd,
            "Choose a primary remote and its mirror, then refresh to compare them.",
        )
    };
    let primary = homes.primary_name().ok_or_else(changed)?;
    let mirror = homes.mirror.as_deref().ok_or_else(changed)?;
    let common = server
        .disk
        .driver
        .common_dir(cwd, &cancel)
        .await
        .map_err(|error| command_error(OPERATION, &input.cwd, &error))?;
    let (comparison, last_error) = tokio::join!(
        mirrors::compare(git, cwd, &homes, &cancel),
        server.source.control.mirror_error(&homes),
    );
    let comparison = comparison.ok_or_else(changed)?;
    if homes != homes::read(git, cwd, &cancel).await? {
        return Err(changed());
    }
    Ok(wire::GitMirrorComparison {
        primary: primary.to_owned(),
        mirror: mirror.to_owned(),
        state: state(comparison.state),
        branches: comparison
            .branches
            .into_iter()
            .map(|branch| wire::GitMirrorBranch {
                name: branch.name,
                state: state(branch.state),
                primary_oid: branch.primary_oid,
                mirror_oid: branch.mirror_oid,
            })
            .collect(),
        reason: comparison.reason,
        last_error,
        grace_ms: server.source.host.push_grace_ms(&common),
    })
}

pub(in crate::methods) async fn rescue(
    server: Arc<Server>,
    input: wire::GitRescueMirrorInput,
) -> Result<(), GitCommandError> {
    whole(&server, |server, cancel| async move {
        let cwd = Path::new(&input.cwd);
        let _lease = server.source.host.action_lease(&input.cwd).await;
        mirrors::rescue(
            &server.disk.driver,
            cwd,
            &input.mirror,
            &input.branch,
            &input.oid,
            &input.local,
            &cancel,
        )
        .await
        .map_err(|error| command_error("GitVcsDriver.rescueMirror", &input.cwd, &error))?;
        refresh(&server, input.cwd);
        Ok(())
    })
    .await
}

pub(in crate::methods) async fn download(
    server: Arc<Server>,
    input: wire::GitDownloadLargeFilesInput,
) -> Result<(), GitCommandError> {
    whole(&server, |server, cancel| async move {
        const OPERATION: &str = "GitVcsDriver.downloadLargeFiles";
        let cwd = Path::new(&input.cwd);
        let _lease = server.source.host.checkout_lease(&input.cwd).await;
        server
            .source
            .host
            .assert_idle(OPERATION, &input.cwd)
            .await?;
        let result = lfs::download(
            &server.disk.git,
            cwd,
            input.confirmation.as_deref(),
            &cancel,
        )
        .await;
        server
            .source
            .broadcaster
            .workflow()
            .invalidate_status(cwd)
            .await;
        refresh(&server, input.cwd);
        result.map(|_| ())
    })
    .await
}

pub(in crate::methods) async fn review_push(
    server: Arc<Server>,
    input: wire::GitHomeInput,
) -> Result<Option<wire::GitLfsEndpoint>, GitCommandError> {
    let cancel = server.stop.child_token();
    let endpoint_info =
        lfs::upload_endpoint(&server.disk.git, Path::new(&input.cwd), &cancel).await?;
    Ok(endpoint_info.map(endpoint))
}
