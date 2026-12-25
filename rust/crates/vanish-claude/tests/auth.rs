//! Sign-in, status and sign-out against a fake `claude`, one account folder at a time.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]

mod common;

use std::path::{Path, PathBuf};

use vanish_claude::account::Account;
use vanish_claude::auth::{AuthError, SignInMethod, is_signed_in, sign_in, sign_out};

/// A launcher for the fake program; Windows runs no scripts by their first line.
fn launcher(dir: &Path) -> PathBuf {
    let script = common::crate_dir().join("tests/fake/claude.mjs");
    let script = script.display();
    #[cfg(windows)]
    {
        let path = dir.join("claude.cmd");
        std::fs::write(&path, format!("@node \"{script}\" %*\r\n")).expect("launcher");
        path
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("claude");
        std::fs::write(&path, format!("#!/bin/sh\nexec node \"{script}\" \"$@\"\n"))
            .expect("launcher");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
        path
    }
}

fn account(state: &Path, folder: &Path) -> Account {
    let mut account = common::account(&[("FAKE_STATE", &state.display().to_string())]);
    account.config_dir = Some(folder.to_path_buf());
    account
}

#[tokio::test]
async fn each_account_signs_in_and_out_in_its_own_folder() {
    let temp = tempfile::tempdir().expect("temp dir");
    let claude = launcher(temp.path());
    let folders = [temp.path().join("work"), temp.path().join("home")];
    for folder in &folders {
        std::fs::create_dir(folder).expect("account folder");
    }
    let work = account(temp.path(), &folders[0]);
    let home = account(temp.path(), &folders[1]);
    assert!(!is_signed_in(&claude, &work).await);

    let mut flow = sign_in(&claude, &work, SignInMethod::ClaudeAi)
        .await
        .expect("a link");
    assert_eq!(flow.url(), "https://claude.ai/oauth/authorize?code=true");
    assert!(matches!(
        flow.submit("two words").await,
        Err(AuthError::BadCode)
    ));
    flow.submit(" the-code ").await.expect("sent");
    assert!(matches!(
        flow.submit("the-code").await,
        Err(AuthError::CodeSent)
    ));
    flow.finish(&claude, &work).await.expect("signed in");

    assert!(is_signed_in(&claude, &work).await);
    assert!(
        !is_signed_in(&claude, &home).await,
        "the other account is untouched"
    );

    let mut wrong = sign_in(&claude, &home, SignInMethod::Console)
        .await
        .expect("a link");
    wrong.submit("nope").await.expect("sent");
    assert!(matches!(
        wrong.finish(&claude, &home).await,
        Err(AuthError::Failed)
    ));

    // The program can finish alone, while the code field is still open.
    let mut alone = account(temp.path(), &folders[1]);
    if let Some(env) = &mut alone.base_env {
        env.insert("FAKE_SIGNS_IN_ALONE".to_owned(), "1".to_owned());
    }
    let mut flow = sign_in(&claude, &alone, SignInMethod::ClaudeAi)
        .await
        .expect("a link");
    tokio::time::timeout(std::time::Duration::from_secs(30), flow.exited())
        .await
        .expect("the program exits by itself");
    flow.submit("the-code").await.expect("too late to matter");
    flow.finish(&claude, &alone).await.expect("signed in");
    assert!(is_signed_in(&claude, &home).await);

    sign_out(&claude, &work).await.expect("signed out");
    assert!(!is_signed_in(&claude, &work).await);
    let calls = std::fs::read_to_string(temp.path().join("calls")).expect("calls");
    assert!(
        calls.contains(&format!("login --claudeai {}", folders[0].display())),
        "{calls}"
    );
    assert!(
        calls.contains(&format!("login --console {}", folders[1].display())),
        "{calls}"
    );
}
