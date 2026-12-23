//! An invented PC: a home folder with the vendors' folders and an Orca data folder.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use vanish_orca::ScanOptions;

pub struct Pc {
    pub root: tempfile::TempDir,
}

impl Pc {
    pub fn new() -> Self {
        let pc = Self {
            root: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir_all(pc.orca()).unwrap();
        pc
    }

    pub fn home(&self) -> PathBuf {
        dunce::canonicalize(self.root.path()).unwrap().join("home")
    }

    pub fn orca(&self) -> PathBuf {
        dunce::canonicalize(self.root.path()).unwrap().join("orca")
    }

    /// Writes a file below the home folder.
    pub fn write(&self, relative: &str, text: &str) -> PathBuf {
        put(&self.home().join(relative), text)
    }

    pub fn options(&self) -> ScanOptions {
        ScanOptions {
            home: self.home(),
            orca_data: self.orca(),
            orca_program: None,
            scratch: Vec::new(),
        }
    }
}

pub fn put(path: &std::path::Path, text: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    path.to_owned()
}
