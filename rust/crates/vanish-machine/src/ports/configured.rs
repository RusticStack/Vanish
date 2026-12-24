//! The addresses a project says its app is at. Only these are ever requested.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::time::Instant;
use url::Url;

const MAX_URLS: usize = 32;
const MAX_LENGTH: usize = 2_048;
const PROBE_LIMIT: Duration = Duration::from_secs(1);
const PROBE_FRESH_FOR: Duration = Duration::from_secs(15);
const PROBES_AT_ONCE: usize = 16;

pub(super) fn is_loopback(host: &str) -> bool {
    matches!(
        host,
        "localhost" | "127.0.0.1" | "0.0.0.0" | "::1" | "[::1]"
    )
}

/// All names of this computer count as one server per port.
pub(super) fn server_key(host: &str, port: u16) -> String {
    if is_loopback(host) {
        format!("loopback:{port}")
    } else {
        format!("{}:{port}", host.to_lowercase())
    }
}

/// The page without its fragment, which is not part of a request.
pub(super) fn page_key(url: &Url) -> String {
    let mut url = url.clone();
    url.set_fragment(None);
    url.into()
}

/// The web addresses on this computer among `urls`, each once.
pub(super) fn normalize(urls: &[String]) -> Vec<Url> {
    let mut normal: Vec<Url> = Vec::new();
    for raw in urls
        .iter()
        .take(MAX_URLS)
        .filter(|raw| raw.len() <= MAX_LENGTH)
    {
        let Ok(mut url) = Url::parse(raw) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") || !url.host_str().is_some_and(is_loopback) {
            continue;
        }
        if url.host_str() == Some("0.0.0.0") && url.set_host(Some("localhost")).is_err() {
            continue;
        }
        if url.as_str().len() <= MAX_LENGTH && !normal.contains(&url) {
            normal.push(url);
        }
    }
    normal
}

struct Probe {
    pid: Option<u32>,
    is_web: bool,
    until: Instant,
}

/// Which pages answered lately, by `page_key`.
#[derive(Default)]
pub(super) struct Probes(HashMap<String, Probe>);

impl Probes {
    /// Whether each page shows a web page. `pid` is the process at the port, if known: another one
    /// is asked again.
    pub(super) async fn check(
        &mut self,
        pages: Vec<(String, Option<u32>)>,
    ) -> HashMap<String, bool> {
        let now = Instant::now();
        self.0.retain(|_, probe| probe.until > now);
        let mut answers = HashMap::new();
        let mut asked = tokio::task::JoinSet::new();
        let permits = Arc::new(Semaphore::new(PROBES_AT_ONCE));
        for (page, pid) in pages {
            if let Some(probe) = self.0.get(&page).filter(|probe| probe.pid == pid) {
                answers.insert(page, probe.is_web);
                continue;
            }
            let permits = permits.clone();
            asked.spawn(async move {
                let _permit = permits.acquire_owned().await;
                let url = page.clone();
                let is_web = tokio::task::spawn_blocking(move || is_web_page(&url)).await;
                (page, pid, is_web.unwrap_or(false))
            });
        }
        while let Some(answer) = asked.join_next().await {
            let Ok((page, pid, is_web)) = answer else {
                continue;
            };
            let until = Instant::now() + PROBE_FRESH_FOR;
            self.0.insert(page.clone(), Probe { pid, is_web, until });
            answers.insert(page, is_web);
        }
        answers
    }
}

/// Asks for the page and looks at the head of the answer only.
fn is_web_page(url: &str) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(PROBE_LIMIT))
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .user_agent("vanish")
        .build()
        .into();
    let Ok(response) = agent.get(url).call() else {
        return false;
    };
    let header = |name: &str| {
        let value = response.headers().get(name)?.to_str().ok()?.trim();
        (!value.is_empty()).then(|| value.to_ascii_lowercase())
    };
    match response.status().as_u16() {
        301 | 302 | 303 | 307 | 308 => header("location").is_some(),
        204 | 205 => false,
        200..=299 => header("content-type").is_some_and(|kind| {
            let kind = kind.split(';').next().unwrap_or_default().trim();
            matches!(kind, "text/html" | "application/xhtml+xml")
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn only_addresses_of_this_computer_are_asked() {
        let urls = [
            "http://localhost:3000/a#top",
            "http://localhost:3000/a#top",
            "http://0.0.0.0:80/",
            "https://[::1]:8443",
            "http://example.com",
            "http://localhost.example.com",
            "http://192.168.1.2:3000",
            "file:///etc/passwd",
            "http://user@example.com@localhost:1",
            "nonsense",
        ];
        let normal = normalize(&urls.map(str::to_owned));
        let normal: Vec<&str> = normal.iter().map(Url::as_str).collect();
        assert_eq!(
            normal,
            [
                "http://localhost:3000/a#top",
                "http://localhost/",
                "https://[::1]:8443/",
                "http://user%40example.com@localhost:1/",
            ]
        );
    }

    fn answer(head: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 1024]);
            let _ = write!(
                stream,
                "HTTP/1.1 {head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        });
        url
    }

    #[test]
    fn a_page_is_told_from_other_answers() {
        assert!(is_web_page(&answer(
            "200 OK\r\nContent-Type: Text/HTML; charset=utf-8"
        )));
        assert!(is_web_page(&answer(
            "302 Found\r\nLocation: http://192.0.2.1/login"
        )));
        assert!(!is_web_page(&answer(
            "200 OK\r\nContent-Type: application/json"
        )));
        assert!(!is_web_page(&answer(
            "404 Not Found\r\nContent-Type: text/html"
        )));
    }
}
