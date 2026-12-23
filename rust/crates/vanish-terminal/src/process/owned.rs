//! Linux: records of the provider processes each server started, so that the next server ends
//! the ones a crashed server left behind. Mirrors `process/providerProcesses.ts`.
//! Only a recorded PID with the same start time is ever signalled.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};
use serde::{Deserialize, Serialize};

use super::table::{parse_stat, read_stat};

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Identity {
    pid: u32,
    start_time: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    hostname: String,
    state_dir: PathBuf,
    owner: Identity,
    processes: Vec<Identity>,
}

/// The identity of a live process: its PID and when it started in this boot.
fn identity(boot: &str, pid: u32) -> Option<Identity> {
    let stat = read_stat(pid)?;
    let (_, fields) = parse_stat(&stat)?;
    if pid < 1 || matches!(fields.first(), Some(&"Z" | &"X")) {
        return None;
    }
    let start = fields.get(19)?;
    Some(Identity {
        pid,
        start_time: format!("{boot}:{start}"),
    })
}

/// A record that lasts as long as this value.
#[derive(Debug)]
pub struct OwnedProcess(PathBuf);

impl Drop for OwnedProcess {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Debug)]
pub struct OwnedProcesses {
    state_dir: PathBuf,
    hostname: String,
    boot: String,
    /// Another server uses this state directory now, so its shared slice must not be stopped.
    pub has_other_live_owner: bool,
    _own: OwnedProcess,
}

fn write_record(state_dir: &Path, record: &Record) -> io::Result<OwnedProcess> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let name = format!("{:032x}", u128::from_le_bytes(random));
    let path = state_dir
        .join("provider-processes")
        .join(format!("{name}.json"));
    let pending = path.with_extension("json.pending");
    fs::write(&pending, serde_json::to_vec(record)?)?;
    fs::rename(&pending, &path)?;
    Ok(OwnedProcess(path))
}

impl OwnedProcesses {
    /// Publishes this server and ends the providers of servers that are gone.
    pub async fn start(state_dir: &Path) -> io::Result<Self> {
        let directory = state_dir.join("provider-processes");
        fs::create_dir_all(&directory)?;
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?
            .trim()
            .to_owned();
        let hostname = fs::read_to_string("/proc/sys/kernel/hostname")?
            .trim()
            .to_owned();
        let own_pid = std::process::id();
        let owner = identity(&boot, own_pid)
            .ok_or_else(|| io::Error::other("cannot identify the server process"))?;
        let record = Record {
            hostname: hostname.clone(),
            state_dir: state_dir.to_owned(),
            owner,
            processes: Vec::new(),
        };
        let own = write_record(state_dir, &record)?;
        let matches = |expected: &Identity| {
            identity(&boot, expected.pid).is_some_and(|i| i.start_time == expected.start_time)
        };
        let mut has_other_live_owner = false;
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != "json") || path == own.0 {
                continue;
            }
            // An incomplete or unknown record never authorizes a signal.
            let Some(record) = fs::read(&path)
                .ok()
                .and_then(|data| serde_json::from_slice::<Record>(&data).ok())
            else {
                continue;
            };
            if record.hostname != hostname || record.state_dir != state_dir {
                continue;
            }
            if matches(&record.owner) {
                has_other_live_owner |= record.owner.pid != own_pid;
                continue;
            }
            let mut survived = false;
            for survivor in &record.processes {
                if survivor.pid == own_pid || survivor.pid < 2 || !matches(survivor) {
                    continue;
                }
                if let Some(pid) = i32::try_from(survivor.pid).ok().and_then(Pid::from_raw) {
                    let _ = kill_process(pid, Signal::KILL);
                }
                for attempt in 0.. {
                    if !matches(survivor) {
                        break;
                    }
                    if attempt == 100 {
                        survived = true;
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
            if survived {
                tracing::warn!("could not stop a provider left by a previous server");
                continue;
            }
            let _ = fs::remove_file(&path);
        }
        Ok(Self {
            state_dir: state_dir.to_owned(),
            hostname,
            boot,
            has_other_live_owner,
            _own: own,
        })
    }

    /// Records a child of this server until the returned value is dropped.
    pub fn register(&self, pid: u32) -> io::Result<OwnedProcess> {
        let unknown = || io::Error::other("cannot identify the spawned provider");
        let provider = identity(&self.boot, pid).ok_or_else(unknown)?;
        let owner = identity(&self.boot, std::process::id()).ok_or_else(unknown)?;
        write_record(
            &self.state_dir,
            &Record {
                hostname: self.hostname.clone(),
                state_dir: self.state_dir.clone(),
                owner,
                processes: vec![provider],
            },
        )
    }
}
