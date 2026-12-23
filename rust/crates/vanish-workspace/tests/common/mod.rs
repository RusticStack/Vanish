//! Real folders, links and a real `git` for the tests.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use tempfile::TempDir;
use vanish_workspace::git::{Git, GitRequest};
use vanish_workspace::known::KnownRoots;

pub struct SystemGit;

impl Git for SystemGit {
    fn run(&self, request: &GitRequest<'_>, stdout: &mut dyn FnMut(&[u8])) -> io::Result<i32> {
        let mut child = Command::new("git")
            .current_dir(request.cwd)
            .args(request.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().expect("stdin");
        let bytes = request.stdin.to_vec();
        let writer = std::thread::spawn(move || input.write_all(&bytes));
        let mut output = child.stdout.take().expect("stdout");
        let mut buffer = [0; 8192];
        loop {
            let read = output.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            stdout(&buffer[..read]);
        }
        let _ = writer.join();
        Ok(child.wait()?.code().unwrap_or(-1))
    }
}

pub fn git() -> Arc<dyn Git> {
    Arc::new(SystemGit)
}

pub fn run_git(cwd: &str, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .args([
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A temporary folder under its real path, so expectations need no resolving.
pub struct Temp {
    pub path: String,
    _directory: TempDir,
}

pub fn temp() -> Temp {
    let directory = TempDir::new().unwrap();
    Temp {
        path: dunce::canonicalize(directory.path())
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        _directory: directory,
    }
}

pub fn at(root: &str, relative: &str) -> String {
    let mut path = PathBuf::from(root);
    path.extend(relative.split('/').filter(|part| !part.is_empty()));
    path.to_string_lossy().into_owned()
}

pub fn put(root: &str, relative: &str, contents: impl AsRef<[u8]>) -> String {
    let path = at(root, relative);
    std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
    std::fs::write(&path, contents).unwrap();
    path
}

pub fn mkdir(root: &str, relative: &str) -> String {
    let path = at(root, relative);
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// A folder link that needs no privilege: a junction on Windows.
pub fn link_dir(target: &str, link: &str) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let status = Command::new("cmd")
            .raw_arg(format!("/c mklink /J \"{link}\" \"{target}\""))
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J {link} {target}");
    }
}

/// A file link, or `false` where Windows does not let this user make one.
pub fn link_file(target: &str, link: &str) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    if made.is_err() {
        eprintln!("SKIPPED: no privilege to create the file link {link}");
    }
    made.is_ok()
}

pub fn roots(project: &str) -> KnownRoots {
    KnownRoots {
        project_roots: vec![project.to_owned()],
        ..KnownRoots::default()
    }
}
