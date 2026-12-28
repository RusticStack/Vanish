//! The real program in a temporary folder, with a home folder of its own.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const VENDORS: [&str; 6] = ["claude", "codex", "agy", "gh", "orca", "orca-ide"];

pub struct Program {
    pub child: Child,
    pub port: u16,
    pub started_in: Duration,
}

pub struct Folders {
    pub root: tempfile::TempDir,
}

impl Folders {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        for name in ["home", "data", "project"] {
            std::fs::create_dir(root.path().join(name)).unwrap();
        }
        Self { root }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// Only the system's own programs and Git are found, so no vendor's program is ever started.
    pub fn search_path(&self) -> std::ffi::OsString {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let kept = std::env::split_paths(&path).filter_map(|folder| {
            let has_vendors = VENDORS.iter().any(|name| {
                [".exe", ".cmd", ""]
                    .iter()
                    .any(|end| folder.join(format!("{name}{end}")).exists())
            });
            if has_vendors {
                self.without_vendors(&folder)
            } else {
                Some(folder)
            }
        });
        std::env::join_paths(kept).unwrap()
    }

    /// Links to everything else in a folder: a Linux system may keep `gh` beside its own programs.
    #[cfg(unix)]
    fn without_vendors(&self, folder: &Path) -> Option<PathBuf> {
        let links = self.path(&folder.to_str()?.replace('/', "-"));
        if !links.exists() {
            std::fs::create_dir(&links).unwrap();
            for program in std::fs::read_dir(folder).unwrap() {
                let (program, name) = program
                    .map(|entry| (entry.path(), entry.file_name()))
                    .unwrap();
                if !VENDORS.iter().any(|vendor| name == *vendor) {
                    std::os::unix::fs::symlink(program, links.join(name)).unwrap();
                }
            }
        }
        Some(links)
    }

    #[cfg(not(unix))]
    fn without_vendors(&self, _folder: &Path) -> Option<PathBuf> {
        None
    }

    pub fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vanish"));
        command
            .args(arguments)
            .current_dir(self.path("home"))
            .env("PATH", self.search_path())
            .env("VANISH_REPLAY", "1")
            // Whoever runs the tests has a profile of their own.
            .env("VANISH_LOGIN_ENVIRONMENT", "1")
            .stdin(Stdio::null());
        for name in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
        ] {
            command.env(name, self.path("home"));
        }
        for name in [
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "VANISH_HOME",
            "ORCA_HOME",
            "VANISH_REAL_ACCOUNTS",
            "VANISH_TAILNET",
        ] {
            command.env_remove(name);
        }
        command
    }

    pub fn start(&self) -> Program {
        self.start_with(|_| {})
    }

    pub fn start_with(&self, change: impl FnOnce(&mut Command)) -> Program {
        let began = Instant::now();
        let data = self.path("data");
        let state = data.join("userdata").join("server-runtime.json");
        let _ = std::fs::remove_file(&state);
        let mut command =
            self.command(&["serve", "--port", "0", "--base-dir", data.to_str().unwrap()]);
        change(&mut command);
        let mut child = command.stdout(Stdio::null()).spawn().unwrap();
        let port = loop {
            let text = std::fs::read_to_string(&state).unwrap_or_default();
            let port = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|state| state["port"].as_u64());
            if let Some(port) = port {
                break u16::try_from(port).unwrap();
            }
            if let Some(status) = child.try_wait().unwrap() {
                panic!("the server ended: {status}");
            }
            assert!(began.elapsed() < Duration::from_secs(60), "no address");
            std::thread::sleep(Duration::from_millis(5));
        };
        Program {
            child,
            port,
            started_in: began.elapsed(),
        }
    }
}

impl Program {
    /// One HTTP request; the status and everything after it.
    pub fn http(&self, method: &str, path: &str, headers: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        let length = if headers.contains("Content-Length") {
            ""
        } else {
            "Content-Length: 0\r\n"
        };
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{length}\
             Connection: close\r\n{headers}\r\n",
            self.port
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        let answer = String::from_utf8_lossy(&answer).into_owned();
        let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
        (status, answer)
    }

    /// Asks the server to end as the app does, and waits for it.
    pub fn end(self) -> Duration {
        self.end_with("/api/shutdown")
    }

    pub fn end_with(mut self, path: &str) -> Duration {
        let began = Instant::now();
        assert_eq!(self.http("POST", path, "x-vanish-app: 1\r\n").0, 202);
        while self.child.try_wait().unwrap().is_none() {
            assert!(began.elapsed() < Duration::from_secs(20), "still running");
            std::thread::sleep(Duration::from_millis(5));
        }
        began.elapsed()
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        // With what it started, which would outlive a killed server.
        if cfg!(windows) {
            let _ = Command::new("taskkill")
                .args(["/T", "/F", "/PID", &self.child.id().to_string()])
                .output();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
