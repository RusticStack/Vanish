//! The web servers that run on a server's computer, in the order the empty browser offers them.

use url::Url;
use vanish_contracts::DiscoveredLocalServerList;
use vanish_preview_wire::address::is_this_computer;

/// A web server that runs now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServer {
    /// The program that listens, when it is known.
    pub program: Option<String>,
    pub host: String,
    pub port: u16,
    /// What to open: the address a script of the project names, if one does.
    pub url: String,
    /// A script of the project names it.
    pub configured: bool,
}

/// The servers of a scan, those of the project's scripts first, then by port.
#[must_use]
pub fn local_servers(scan: &DiscoveredLocalServerList, configured: &[String]) -> Vec<LocalServer> {
    let mut named: Vec<(String, u16, Url)> = Vec::new();
    for url in configured {
        let Some((host, port, url)) = local(url) else {
            continue;
        };
        if !named.iter().any(|held| same(held, &host, port)) {
            named.push((host, port, url));
        }
    }
    // A server that asks for the named addresses itself answers with the one that works.
    let probed = scan.configured_url_probing.is_some();
    let mut servers: Vec<LocalServer> = scan
        .servers
        .iter()
        .filter_map(|server| {
            let port = u16::try_from(server.port).ok()?;
            let named = named.iter().find(|held| same(held, &server.host, port));
            let url = match named {
                Some((_, _, url)) if !probed => url.to_string(),
                _ => server.url.clone(),
            };
            Some(LocalServer {
                program: server.process_name.clone(),
                host: server.host.clone(),
                port,
                url,
                configured: named.is_some(),
            })
        })
        .collect();
    servers.sort_by_key(|server| (!server.configured, server.port));
    servers
}

fn same(held: &(String, u16, Url), host: &str, port: u16) -> bool {
    held.1 == port
        && (held.0.eq_ignore_ascii_case(host)
            || (is_this_computer(&held.0) && is_this_computer(host)))
}

fn local(url: &str) -> Option<(String, u16, Url)> {
    let url = Url::parse(url).ok()?;
    let host = url
        .host_str()
        .filter(|host| is_this_computer(host))?
        .to_owned();
    let web = matches!(url.scheme(), "http" | "https");
    let port = url
        .port_or_known_default()
        .filter(|port| web && *port > 0)?;
    Some((host, port, url))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn servers_of_the_project_come_first_with_their_own_address() {
        let found = |host: &str, port: u16| {
            json!({
                "host": host, "port": port, "url": format!("http://{host}:{port}"),
                "processName": "node", "pid": 7, "terminal": null,
            })
        };
        let scan = |probing: bool| {
            let mut scan = json!({
                "servers": [found("127.0.0.1", 3000), found("localhost", 9000), found("localhost", 80)],
                "scannedAt": "2026-01-01T00:00:00.000Z",
            });
            if probing {
                scan["configuredUrlProbing"] = true.into();
            }
            serde_json::from_value::<DiscoveredLocalServerList>(scan).unwrap()
        };
        let configured = [
            "http://localhost:9000/app?x=1".to_owned(),
            "https://example.com:3000/".to_owned(),
            "ftp://localhost:80/".to_owned(),
            "no address".to_owned(),
        ];
        let shown = |probing| -> Vec<(u16, String, bool)> {
            local_servers(&scan(probing), &configured)
                .into_iter()
                .map(|server| (server.port, server.url, server.configured))
                .collect()
        };
        assert_eq!(
            shown(false),
            [
                (9000, "http://localhost:9000/app?x=1".to_owned(), true),
                (80, "http://localhost:80".to_owned(), false),
                (3000, "http://127.0.0.1:3000".to_owned(), false),
            ]
        );
        assert_eq!(shown(true)[0].1, "http://localhost:9000");
    }
}
