//! The owner's other computers, as the installed Tailscale names them. Only the documented
//! `tailscale status --json` is run, which changes nothing.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tailnet {
    /// There is no Tailscale program.
    Missing,
    Off,
    On {
        name: String,
        peers: Vec<Peer>,
    },
}

/// A computer of the same user that can run Vanish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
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
pub struct Node {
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

/// Online Android devices of the same untagged user. A missing user id grants nothing.
#[must_use]
pub fn phones<'a>(owner: Option<u64>, peers: impl Iterator<Item = &'a Node>) -> Vec<IpAddr> {
    let Some(owner) = owner.filter(|id| *id != 0) else {
        return Vec::new();
    };
    peers
        .filter(|node| {
            node.user == owner
                && node.online
                && node.os.eq_ignore_ascii_case("android")
                && node.tags.as_ref().is_none_or(Vec::is_empty)
        })
        .flat_map(|node| node.addresses.iter().flatten().copied())
        .filter(|ip| crate::discovery::peer(*ip))
        .collect()
}

/// # Errors
/// When this is not the JSON of `tailscale status`.
pub fn parse(json: &str) -> Result<Tailnet, serde_json::Error> {
    listed(json, None)
}

fn listed(json: &str, announce: Option<u16>) -> Result<Tailnet, serde_json::Error> {
    let status: Status = serde_json::from_str(json)?;
    let Some(this) = status.this.filter(|_| status.backend_state == "Running") else {
        return Ok(Tailnet::Off);
    };
    let nodes = status.peer.unwrap_or_default();
    if let Some(port) = announce
        && this.tags.as_ref().is_none_or(Vec::is_empty)
    {
        let phones = phones(Some(this.user), nodes.values());
        crate::discovery::announce(this.addresses.iter().flatten().copied(), &phones, port);
    }
    let mut peers: Vec<Peer> = nodes
        .into_values()
        // Servers let in only the owner's own devices; a tagged one belongs to nobody.
        .filter(|node| {
            this.user != 0
                && this.tags.as_ref().is_none_or(Vec::is_empty)
                && node.user == this.user
                && node.tags.as_ref().is_none_or(Vec::is_empty)
        })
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

/// Asks the `tailscale` program.
///
/// # Errors
/// When it does not answer in time or answers something else.
pub async fn look(program: Option<&Path>, announce: Option<u16>) -> io::Result<Tailnet> {
    let Some(program) = program else {
        return Ok(Tailnet::Missing);
    };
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
    match listed(&text, announce) {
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
    fn announcements_are_only_for_the_owners_online_phones() {
        let nodes: Vec<Node> = serde_json::from_str(r#"[
            {"UserID":7,"OS":"Android","Online":true,"TailscaleIPs":["100.71.1.1","fd7a:115c:a1e0::1","10.0.0.1"]},
            {"UserID":7,"OS":"android","Online":true,"Tags":["tag:phone"],"TailscaleIPs":["100.71.1.2"]},
            {"UserID":7,"OS":"android","Online":false,"TailscaleIPs":["100.71.1.3"]},
            {"UserID":7,"OS":"windows","Online":true,"TailscaleIPs":["100.71.1.4"]},
            {"UserID":9,"OS":"android","Online":true,"TailscaleIPs":["100.71.1.5"]},
            {"OS":"android","Online":true,"TailscaleIPs":["100.71.1.6"]}
        ]"#).unwrap();
        let targets = phones(Some(7), nodes.iter());
        assert_eq!(
            targets.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["100.71.1.1", "fd7a:115c:a1e0::1"]
        );
        assert!(phones(None, nodes.iter()).is_empty());
        assert!(phones(Some(0), nodes.iter()).is_empty());
    }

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
