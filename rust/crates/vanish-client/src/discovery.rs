//! A bounded, foreground search for a computer. Android may give a single route covering
//! the whole tailnet. Never expand one into addresses or fall back to the local network.

use std::collections::{HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use vanish_tailnet::discovery::{PORT, peer, sender};

use crate::{Found, Reach, reach};

const LIMIT: usize = 64;

#[derive(Debug, Default)]
pub struct Routes {
    local: Vec<IpAddr>,
    hosts: Vec<IpAddr>,
}

impl Routes {
    /// The local addresses and host routes of the active VPN, one per line.
    #[must_use]
    pub fn parse(lines: &str) -> Self {
        let mut routes = Self::default();
        for line in lines.lines() {
            let Some((kind, value)) = line.split_once(' ') else {
                continue;
            };
            let Some((address, prefix)) = value.split_once('/') else {
                continue;
            };
            let Ok(ip) = address.parse::<IpAddr>() else {
                continue;
            };
            if !peer(ip) {
                continue;
            }
            match kind {
                "local" if !routes.local.iter().any(|a| a.is_ipv4() == ip.is_ipv4()) => {
                    routes.local.push(ip)
                }
                "route"
                    if prefix == (if ip.is_ipv4() { "32" } else { "128" })
                        && routes.hosts.len() < LIMIT
                        && !routes.hosts.contains(&ip) =>
                {
                    routes.hosts.push(ip)
                }
                _ => {}
            }
        }
        routes.hosts.retain(|ip| {
            !routes.local.contains(ip)
                && routes
                    .local
                    .iter()
                    .any(|local| local.is_ipv4() == ip.is_ipv4())
        });
        routes.hosts.sort_by_key(IpAddr::is_ipv6);
        routes
    }

    #[must_use]
    pub fn connected(&self) -> bool {
        !self.local.is_empty()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Computer {
    pub address: SocketAddr,
    pub name: String,
    pub environment_id: String,
}

fn identified(address: SocketAddr, found: Found) -> Option<Computer> {
    let name = found.label.trim();
    let environment_id = found.environment_id?.to_string();
    if name.is_empty()
        || name.len() > 256
        || name.chars().any(char::is_control)
        || environment_id.trim().is_empty()
    {
        return None;
    }
    Some(Computer {
        address,
        name: name.to_owned(),
        environment_id,
    })
}

async fn listen(local: IpAddr, hints: mpsc::Sender<SocketAddr>) {
    let Ok(socket) = UdpSocket::bind((local, PORT)).await else {
        return;
    };
    let mut buffer = [0; 32];
    for _ in 0..LIMIT {
        let Ok((size, from)) = socket.recv_from(&mut buffer).await else {
            break;
        };
        if let Some(address) = sender(from.ip(), &buffer[..size])
            && hints.send(address).await.is_err()
        {
            break;
        }
    }
}

async fn ask(local: IpAddr, address: SocketAddr) -> Option<Computer> {
    let answer = reach::environment(format!("ws://{address}"), Reach::FromTailnet(local));
    let found = tokio::time::timeout(Duration::from_secs(3), answer)
        .await
        .ok()?
        .ok()?;
    identified(address, found)
}

pub(crate) async fn discover(routes: Routes, out: mpsc::Sender<Computer>) {
    if !routes.connected() {
        return;
    }
    let mut listeners = JoinSet::new();
    let (hints, mut heard) = mpsc::channel(8);
    for &local in &routes.local {
        listeners.spawn_local(listen(local, hints.clone()));
    }
    drop(hints);
    let mut waiting: VecDeque<_> = routes
        .hosts
        .into_iter()
        .map(|ip| SocketAddr::new(ip, PORT))
        .collect();
    // A route may have answered "not running" just before the PC started. Let its first
    // announcement retry it, but ignore repeated packets from the same address.
    let mut announced = HashSet::new();
    let mut shown = HashSet::new();
    let mut running = JoinSet::new();
    let end = tokio::time::sleep(Duration::from_secs(25));
    tokio::pin!(end);
    let mut listening = true;
    loop {
        while running.len() < 6
            && let Some(address) = waiting.pop_front()
        {
            let ip = address.ip();
            if routes.local.contains(&ip) {
                continue;
            }
            if let Some(&local) = routes
                .local
                .iter()
                .find(|local| local.is_ipv4() == ip.is_ipv4())
            {
                running.spawn_local(ask(local, address));
            }
        }
        if !listening && running.is_empty() {
            return;
        }
        tokio::select! {
            biased;
            () = out.closed() => return,
            () = &mut end => return,
            hint = heard.recv(), if listening => match hint {
                Some(address) if announced.len() < 16 && announced.insert(address) => {
                    waiting.retain(|pending| *pending != address);
                    waiting.push_front(address);
                }
                Some(_) => {}
                None => listening = false,
            },
            answer = running.join_next(), if !running.is_empty() => {
                if let Some(Ok(Some(computer))) = answer
                    && shown.insert(computer.environment_id.clone())
                    && (out.try_send(computer).is_err() || shown.len() == 16) {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn individual_vpn_routes_only_with_a_matching_local_address() {
        let lines = "local 100.64.10.1/32\nroute 100.64.10.1/32\nroute 100.64.10.2/32\n\
            route 100.64.10.2/32\nroute 100.64.0.0/10\nroute 100.100.100.100/32\n\
            route 192.168.10.5/32\nroute fd7a:115c:a1e0::3/128\nroute fd7a:115c:a1e0::/48";
        assert_eq!(
            Routes::parse(lines).hosts,
            ["100.64.10.2".parse::<IpAddr>().unwrap()]
        );
        let both = Routes::parse(&format!("local fd7a:115c:a1e0::1/128\n{lines}"));
        assert_eq!(both.hosts.len(), 2);
        assert_eq!(both.hosts[1].to_string(), "fd7a:115c:a1e0::3");
        assert!(!Routes::parse("local 10.1.1.1/24\nroute 100.64.10.2/32").connected());
    }

    #[test]
    fn the_server_must_identify_itself() {
        let pc = "100.72.11.5:8264".parse().unwrap();
        let found = |json| identified(pc, vanish_contracts::json::from_str(json).unwrap());
        assert!(found(r#"{"label":"desk"}"#).is_none());
        assert!(found(r#"{"label":"  ","environmentId":"pc1"}"#).is_none());
        assert_eq!(
            found(r#"{"label":" My PC ","environmentId":"pc1"}"#)
                .unwrap()
                .name,
            "My PC"
        );
    }

    #[tokio::test]
    async fn identification_uses_the_normal_application_request_and_honors_refusal() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        tokio::task::LocalSet::new()
            .run_until(async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = listener.local_addr().unwrap();
                for (status, body, allowed) in [
                    (
                        "200 OK",
                        r#"{"label":"Studio","environmentId":"pc1"}"#,
                        true,
                    ),
                    (
                        "403 Forbidden",
                        r#"{"code":"refused","message":"Another owner"}"#,
                        false,
                    ),
                    ("200 OK", r#"{"label":"Other service"}"#, false),
                ] {
                    let serve = async {
                        let (mut socket, _) = listener.accept().await.unwrap();
                        let mut request = BufReader::new(&mut socket).lines();
                        assert_eq!(
                            request.next_line().await.unwrap().as_deref(),
                            Some("GET /.well-known/vanish/environment HTTP/1.1")
                        );
                        let mut headers = Vec::new();
                        while let Some(header) = request.next_line().await.unwrap() {
                            if header.is_empty() {
                                break;
                            }
                            headers.push(header);
                        }
                        let (key, value) = crate::connection::APP_HEADER;
                        assert!(headers.contains(&format!("{key}: {value}")));
                        assert!(headers.contains(&format!("host: {address}")));
                        let reply = format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        );
                        socket.write_all(reply.as_bytes()).await.unwrap();
                    };
                    let query = reach::environment(format!("ws://{address}"), Reach::Anywhere);
                    let ((), answer) = tokio::join!(serve, query);
                    assert_eq!(
                        answer
                            .ok()
                            .and_then(|found| identified(address, found))
                            .is_some(),
                        allowed
                    );
                }
            })
            .await;
    }
}
