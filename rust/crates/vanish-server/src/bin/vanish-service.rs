//! What the Task Scheduler of Windows starts when somebody signs in: runs the server without a
//! window and starts it again after a crash. On Linux systemd does that itself.

// With a console Windows would show a window of it.
#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::process::ExitCode;

use vanish_launch::{Launch, service};

fn launch() -> Option<Launch> {
    let mut port = vanish_launch::PORT;
    let mut base_dir = None;
    let mut words = std::env::args_os().skip(1);
    while let Some(word) = words.next() {
        match word.to_str()? {
            "--port" => port = words.next()?.to_str()?.parse().ok()?,
            "--base-dir" => base_dir = Some(PathBuf::from(words.next()?)),
            _ => return None,
        }
    }
    let program = format!("vanish{}", std::env::consts::EXE_SUFFIX);
    Some(Launch {
        program: std::env::current_exe().ok()?.with_file_name(program),
        base_dir: base_dir?,
        port,
    })
}

fn main() -> ExitCode {
    let Some(launch) = launch() else {
        return ExitCode::from(2);
    };
    service::keep(&launch);
    ExitCode::SUCCESS
}
