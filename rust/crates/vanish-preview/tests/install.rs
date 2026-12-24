//! The install of the browser from a local server with invented archives.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::io::{Cursor, Write as _};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use support::{Reply, Site};
use vanish_preview::install::{Install, InstallError, Release};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const PROGRAM: &str = if cfg!(windows) {
    "chrome-headless-shell.exe"
} else {
    "chrome-headless-shell"
};
const PATIENCE: Duration = Duration::from_secs(20);

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in files {
        let options = SimpleFileOptions::default().unix_permissions(0o755);
        archive.start_file(*name, options).unwrap();
        archive.write_all(body).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn good() -> Vec<u8> {
    let program = format!("chrome-headless-shell-test/{PROGRAM}");
    archive(&[
        (&program, b"the program"),
        ("chrome-headless-shell-test/locales/en-US.pak", b"words"),
    ])
}

fn release(site: &Site, body: &[u8]) -> Release {
    let sha256 = Sha256::digest(body)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Release {
        version: "159.0.1.2".to_owned(),
        platform: "test".to_owned(),
        url: site.url("/browser.zip"),
        bytes: body.len() as u64,
        sha256,
    }
}

async fn serving(body: Vec<u8>) -> Site {
    Site::new(move |_| Reply::of("application/zip", &body)).await
}

/// What an install leaves in its folder.
fn left(base: &Path) -> Vec<String> {
    let root = base.join("tools/chrome-headless-shell/test");
    let mut names: Vec<String> = std::fs::read_dir(root)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

async fn refused(body: Vec<u8>, change: impl FnOnce(&mut Release)) -> String {
    let base = tempfile::tempdir().unwrap();
    let site = serving(body.clone()).await;
    let mut release = release(&site, &body);
    change(&mut release);
    let install = Install::with(base.path(), Some(release), PATIENCE);
    let error = install.executable().await.unwrap_err();
    assert_eq!(left(base.path()), Vec::<String>::new(), "{error}");
    assert!(install.installed().is_none());
    // Nothing next to the install folder either.
    assert_eq!(std::fs::read_dir(base.path()).unwrap().count(), 1);
    error.to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_pinned_archive_is_installed_once() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("tools/chrome-headless-shell/test");
    for old in ["157.0.0.1", "158.0.0.1", "99.0.0.1"] {
        std::fs::create_dir_all(root.join(old)).unwrap();
    }
    let body = good();
    let site = serving(body.clone()).await;
    let install = Install::with(base.path(), Some(release(&site, &body)), PATIENCE);
    assert!(install.installed().is_none());

    let (first, second) = tokio::join!(install.executable(), install.executable());
    let program = first.unwrap();
    assert_eq!(second.unwrap(), program);
    assert_eq!(std::fs::read(&program).unwrap(), b"the program");
    assert_eq!(install.installed(), Some(program.clone()));
    assert_eq!(install.executable().await.unwrap(), program);
    assert_eq!(site.asked.lock().unwrap().len(), 1);
    // Another server may still run the version before.
    assert_eq!(left(base.path()), ["158.0.0.1", "159.0.1.2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_file_than_the_pinned_one_is_not_installed() {
    let hash = refused(good(), |release| release.sha256 = "0".repeat(64)).await;
    assert!(hash.contains("failed its size or SHA-256 check"), "{hash}");
    let size = refused(good(), |release| release.bytes += 1).await;
    assert!(size.contains("size did not match"), "{size}");
    let gone = refused(good(), |release| {
        release.url = "http://127.0.0.1:1/browser.zip".to_owned()
    })
    .await;
    assert!(
        gone.contains("Check this machine's network access"),
        "{gone}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archive_writes_nothing_outside_its_folder() {
    let program = format!("chrome-headless-shell-test/{PROGRAM}");
    // The names are changed in the finished archive, because its writer would refuse them.
    let named = |name: &str, wanted: &str| {
        assert_eq!(name.len(), wanted.len());
        let mut body = archive(&[(&program, b"the program"), (name, b"planted")]);
        for at in 0..body.len() - name.len() {
            if body[at..].starts_with(name.as_bytes()) {
                body[at..at + name.len()].copy_from_slice(wanted.as_bytes());
            }
        }
        body
    };
    for (name, wanted) in [
        (
            "chrome-headless-shell-test/aa/planted",
            "chrome-headless-shell-test/../planted",
        ),
        (
            "chrome-headless-shell-test/aabplanted",
            "chrome-headless-shell-test/..\\planted",
        ),
        (
            "chrome-headless-shell-test/C_/planted",
            "chrome-headless-shell-test/C:/planted",
        ),
        (
            "chrome-headless-shell-test/_/planted",
            "chrome-headless-shell-test///planted",
        ),
        ("another-folder/planted", "/nother-folder/planted"),
        ("another-folder/planted", "another-folder/planted"),
    ] {
        let error = refused(named(name, wanted), |_| ()).await;
        assert!(
            error.contains("unexpected or unsafe entry"),
            "{wanted}: {error}"
        );
    }
    let mut linked = ZipWriter::new(Cursor::new(Vec::new()));
    linked
        .add_symlink(&program, "../../outside", SimpleFileOptions::default())
        .unwrap();
    let error = refused(linked.finish().unwrap().into_inner(), |_| ()).await;
    assert!(error.contains("unexpected or unsafe entry"), "{error}");

    let empty = archive(&[("chrome-headless-shell-test/readme", b"no program")]);
    let error = refused(empty, |_| ()).await;
    assert!(
        error.contains("does not contain chrome-headless-shell"),
        "{error}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_caller_hears_of_the_progress_and_the_install_goes_on() {
    let base = tempfile::tempdir().unwrap();
    let body = good();
    let slow = body.clone();
    let site =
        Site::new(move |_| Reply::of("application/zip", &slow).after(Duration::from_millis(400)))
            .await;
    let install = Install::with(
        base.path(),
        Some(release(&site, &body)),
        Duration::from_millis(50),
    );
    let waiting = install.executable().await.unwrap_err();
    assert_eq!(
        waiting,
        InstallError::Installing("0 of 0 MB downloaded".to_owned())
    );
    let done = async {
        loop {
            match install.executable().await {
                Err(InstallError::Installing(_)) => {}
                outcome => break outcome,
            }
        }
    };
    tokio::time::timeout(PATIENCE, done).await.unwrap().unwrap();
    assert_eq!(site.asked.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_is_told_once_and_the_next_call_tries_again() {
    let base = tempfile::tempdir().unwrap();
    let body = good();
    let answers = std::sync::atomic::AtomicUsize::new(0);
    let served = body.clone();
    let site = Site::new(move |_| {
        if answers.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
            Reply::html("not now").status(503)
        } else {
            Reply::of("application/zip", &served)
        }
    })
    .await;
    let install = Install::with(base.path(), Some(release(&site, &body)), PATIENCE);
    assert!(matches!(
        install.executable().await,
        Err(InstallError::Failed(_))
    ));
    install.executable().await.unwrap();
}
