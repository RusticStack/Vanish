//! Cargo's compiler wrapper on the unsigned runners. Cargo can start several compilers at once.
//! Keep their intervals separate and pass its diagnostics and artifacts through immediately.

use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{self, Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn main() -> io::Result<ExitCode> {
    let mut args = env::args_os().skip(1);
    let mut compiler = Command::new(
        args.next()
            .ok_or_else(|| io::Error::other("missing compiler"))?,
    );
    let mut args: Vec<_> = args.collect();
    let crate_name = args
        .windows(2)
        .find(|pair| pair[0] == "--crate-name")
        .map(|pair| pair[1].clone());
    let kind = args
        .windows(2)
        .find(|pair| pair[0] == "--crate-type")
        .map(|pair| pair[1].clone());
    let mut added = false;
    if crate_name.is_some() && kind.is_some() {
        let unstable = args.iter().any(|arg| arg == "-Zunstable-options");
        for arg in &mut args {
            if let Some(json) = arg.to_str().and_then(|arg| arg.strip_prefix("--json="))
                && !json.split(',').any(|value| value == "timings")
            {
                arg.push(",timings");
                added = true;
            }
        }
        if added && !unstable {
            args.push("-Zunstable-options".into());
        }
    }

    let started = millis();
    let mut child = compiler.args(args).stderr(Stdio::piped()).spawn()?;
    let mut events = Vec::new();
    let mut input = BufReader::new(
        child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("missing stderr"))?,
    );
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? > 0 {
        let timing = line.starts_with(br#"{"$message_type":"section_timing""#);
        if timing {
            events.extend_from_slice(&line);
        }
        if !timing || !added {
            io::stderr().write_all(&line)?;
        }
        line.clear();
    }
    let exit = child.wait()?;
    if let (Some(name), Some(kind), Some(folder)) =
        (crate_name, kind, env::var_os("VANISH_BUILD_TIMINGS"))
    {
        let file = PathBuf::from(folder).join(format!("{started}-{}.times", process::id()));
        let mut file = fs::File::create(file)?;
        writeln!(
            file,
            "{started} {} {} {}",
            millis(),
            name.to_string_lossy(),
            kind.to_string_lossy()
        )?;
        file.write_all(&events)?;
    }
    Ok(ExitCode::from(
        exit.code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(1),
    ))
}
