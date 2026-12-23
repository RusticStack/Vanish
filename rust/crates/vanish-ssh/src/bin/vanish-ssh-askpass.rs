//! The program `ssh` runs to ask a password or passphrase, for an app that does not use itself.

use std::process::ExitCode;

fn main() -> ExitCode {
    vanish_ssh::askpass::run_if_requested().unwrap_or(ExitCode::FAILURE)
}
