//! One HTTP request at a time over a plain socket.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

/// This computer is shared with other work.
const PATIENCE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
pub struct Client {
    port: u16,
}

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name));
        found.map(|(_, value)| value.as_str())
    }

    /// The JSON-RPC message, also of an answer that came as a stream.
    pub fn message(&self) -> Value {
        let event = self
            .body
            .lines()
            .find_map(|line| line.strip_prefix("data: "));
        serde_json::from_str(event.unwrap_or(&self.body)).unwrap_or(Value::Null)
    }
}

/// Takes the lengths out of a body in chunks.
fn joined(mut rest: &str) -> String {
    let mut body = String::new();
    while let Some((size, after)) = rest.split_once("\r\n") {
        let size = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        body.push_str(&after[..size]);
        rest = after[size..].trim_start_matches("\r\n");
    }
    body
}

impl Client {
    pub fn new(port: u16) -> Self {
        Self { port }
    }

    pub async fn send(&self, method: &str, headers: &[(&str, &str)], body: &str) -> Reply {
        let work = async {
            let mut socket = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
            let mut head = format!(
                "{method} /mcp HTTP/1.1\r\nhost: 127.0.0.1:{}\r\nconnection: close\r\ncontent-length: {}\r\n",
                self.port,
                body.len()
            );
            for (name, value) in headers {
                head.push_str(&format!("{name}: {value}\r\n"));
            }
            socket
                .write_all(format!("{head}\r\n{body}").as_bytes())
                .await
                .unwrap();
            let mut bytes = Vec::new();
            socket.read_to_end(&mut bytes).await.unwrap();
            String::from_utf8(bytes).unwrap()
        };
        let text = tokio::time::timeout(PATIENCE, work)
            .await
            .expect("an answer in time");
        let (head, body) = text.split_once("\r\n\r\n").expect("an HTTP answer");
        let mut lines = head.lines();
        let status = lines
            .next()
            .and_then(|line| line.split(' ').nth(1))
            .unwrap();
        let headers: Vec<(String, String)> = lines
            .filter_map(|line| line.split_once(": "))
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        let chunked = headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("transfer-encoding") && value == "chunked"
        });
        Reply {
            status: status.parse().unwrap(),
            body: if chunked {
                joined(body)
            } else {
                body.to_owned()
            },
            headers,
        }
    }

    /// A POST with the headers every program sends, except those `headers` gives itself.
    pub async fn post(&self, headers: &[(&str, &str)], body: &str) -> Reply {
        let mut all = vec![
            ("x-vanish-app", "agent"),
            ("content-type", "application/json"),
            ("accept", "application/json, text/event-stream"),
        ];
        all.retain(|(name, _)| !headers.iter().any(|(own, _)| own == name));
        all.extend(headers);
        self.send("POST", &all, body).await
    }

    pub async fn request(
        &self,
        token: &str,
        extra: &[(&str, &str)],
        method: &str,
        params: Value,
    ) -> Reply {
        let authorization = format!("Bearer {token}");
        let mut headers = vec![("authorization", authorization.as_str())];
        headers.extend(extra);
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        self.post(&headers, &body.to_string()).await
    }

    pub async fn call(
        &self,
        token: &str,
        extra: &[(&str, &str)],
        tool: &str,
        arguments: &Value,
    ) -> Reply {
        self.request(
            token,
            extra,
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
        )
        .await
    }
}
