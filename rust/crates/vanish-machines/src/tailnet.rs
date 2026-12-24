//! The owner's other computers, as the installed Tailscale names them. Only the documented
//! `tailscale status --json` is run, which changes nothing.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(8);

/// The Windows installer does not always put `tailscale` on the path.
#[must_use]
pub fn program() -> PathBuf {
    #[cfg(windows)]
    if let Some(files) = std::env::var_os("ProgramFiles") {
        let installed = PathBuf::from(files).join("Tailscale").join("tailscale.exe");
        if installed.is_file() {
            return installed;
        }
    }
    PathBuf::from("tailscale")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Tailnet {
    Missing,
    Off,
    On { name: String, peers: Vec<Peer> },
}

/// A computer of the same user that can run Vanish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Peer {
    /// Its full name in the tailnet, which stays when the address changes.
    pub name: String,
    pub label: String,
    pub address: String,
    pub os: String,
    pub online: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    backend_state: String,
    #[serde(rename = "Self")]
    this: Option<Node>,
    peer: Option<HashMap<String, Node>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Node {
    #[serde(default, rename = "TailscaleIPs")]
    addresses: Option<Vec<IpAddr>>,
    #[serde(default, rename = "DNSName")]
    dns_name: String,
    #[serde(default)]
    host_name: String,
    #[serde(default, rename = "UserID")]
    user: u64,
    #[serde(default)]
    tags: Option<Vec<String>>,
    #[serde(default, rename = "OS")]
    os: String,
    #[serde(default)]
    online: bool,
}

impl Node {
    fn name(&self) -> String {
        let name = self.dns_name.trim_end_matches('.');
        if name.is_empty() {
            &self.host_name
        } else {
            name
        }
        .to_owned()
    }

    fn label(&self) -> String {
        let name = self.name();
        name.split('.').next().unwrap_or_default().to_owned()
    }

    /// The IPv4 address if it has one: easier to read and to type.
    fn address(&self) -> Option<String> {
        let addresses = self.addresses.as_deref()?;
        addresses
            .iter()
            .find(|address| address.is_ipv4())
            .or_else(|| addresses.first())
            .map(ToString::to_string)
    }
}

pub(crate) fn parse(json: &str) -> Result<Tailnet, serde_json::Error> {
    let status: Status = serde_json::from_str(json)?;
    let Some(this) = status.this.filter(|_| status.backend_state == "Running") else {
        return Ok(Tailnet::Off);
    };
    let mut peers: Vec<Peer> = status
        .peer
        .unwrap_or_default()
        .into_values()
        // Servers let in only the owner's own devices; a tagged one belongs to nobody.
        .filter(|node| node.user == this.user && node.tags.as_ref().is_none_or(Vec::is_empty))
        .filter_map(|node| {
            let os = node.os.to_ascii_lowercase();
            // Vanish's server is made for these.
            if !matches!(os.as_str(), "windows" | "linux") {
                return None;
            }
            Some(Peer {
                name: node.name(),
                label: node.label(),
                address: node.address()?,
                os,
                online: node.online,
            })
        })
        .collect();
    peers.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Tailnet::On {
        name: this.label(),
        peers,
    })
}

pub(crate) async fn look(program: &Path) -> io::Result<Tailnet> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(["status", "--json"])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = match tokio::time::timeout(TIMEOUT, command.output()).await {
        Err(_) => return Err(io::ErrorKind::TimedOut.into()),
        Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound => return Ok(Tailnet::Missing),
        Ok(output) => output?,
    };
    // Stopped, it still prints its state but ends with 1 on some systems.
    let text = String::from_utf8_lossy(&output.stdout);
    match parse(&text) {
        Ok(tailnet) => Ok(tailnet),
        Err(_) if !output.status.success() => Ok(Tailnet::Off),
        Err(error) => Err(io::Error::other(error)),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    #[test]
    fn only_the_owners_own_computers_are_offered() {
        let json = r#"{"BackendState":"Running",
            "Self":{"DNSName":"desk.tail1.ts.net.","HostName":"DESK","UserID":7,"OS":"windows"},
            "Peer":{
              "a":{"DNSName":"attic.tail1.ts.net.","HostName":"attic","UserID":7,"OS":"linux",
                   "TailscaleIPs":["fd7a::1","100.64.0.2"],"Online":false},
              "b":{"DNSName":"friend.tail1.ts.net.","UserID":8,"OS":"linux","TailscaleIPs":["100.64.0.3"]},
              "c":{"DNSName":"phone.tail1.ts.net.","UserID":7,"OS":"android","TailscaleIPs":["100.64.0.4"]},
              "d":{"DNSName":"robot.tail1.ts.net.","UserID":7,"OS":"linux","Tags":["tag:ci"],
                   "TailscaleIPs":["100.64.0.5"]}}}"#;
        let Tailnet::On { name, peers } = parse(json).unwrap() else {
            panic!("it is on");
        };
        assert_eq!(name, "desk");
        assert_eq!(
            peers,
            [Peer {
                name: "attic.tail1.ts.net".to_owned(),
                label: "attic".to_owned(),
                address: "100.64.0.2".to_owned(),
                os: "linux".to_owned(),
                online: false,
            }]
        );
        assert_eq!(
            parse(r#"{"BackendState":"Stopped"}"#).unwrap(),
            Tailnet::Off
        );
    }
}
