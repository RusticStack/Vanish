//! The tools of `/mcp`, called as an agent outside Vanish calls them.

use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use http::{Request, header};
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use vanish_http::APP_HEADER;

use super::Failure;
use super::args::Args;
use super::link::{APP, Server};

const SESSION_HEADER: &str = "mcp-session-id";
const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_ANSWER_BYTES: usize = 64 * 1024 * 1024;

pub(super) struct Tools {
    server: Server,
    session: String,
    asked: AtomicU64,
}

#[derive(Deserialize)]
struct Answer {
    result: Option<Value>,
    error: Option<Refusal>,
}

#[derive(Deserialize)]
struct Refusal {
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Called {
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    structured_content: Value,
    #[serde(default)]
    content: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    #[serde(default)]
    text: String,
}

/// The answer in a body: all of it, or the event that carries it after those that say the
/// server is still at it.
fn answer_in(body: &[u8]) -> Option<Answer> {
    let answered = |text: &[u8]| {
        let answer: Answer = serde_json::from_slice(text).ok()?;
        (answer.result.is_some() || answer.error.is_some()).then_some(answer)
    };
    answered(body).or_else(|| {
        let mut lines = body.split(|byte| *byte == b'\n');
        lines.find_map(|line| answered(line.strip_prefix(b"data:")?.trim_ascii()))
    })
}

/// A tool refuses with a code and a sentence; the sentence is for people.
fn refusal(parts: Vec<Part>) -> Failure {
    let text = parts
        .into_iter()
        .map(|part| part.text)
        .find(|text| !text.is_empty());
    let text = text.unwrap_or_else(|| "The tool call failed.".to_owned());
    match serde_json::from_str::<Refusal>(&text) {
        Ok(refusal) => Failure::new(refusal.message),
        Err(_) => Failure::new(text),
    }
}

impl Tools {
    pub(super) async fn open(args: &Args) -> Result<Self, Failure> {
        let mut tools = Self {
            server: Server::find(args)?,
            session: String::new(),
            asked: AtomicU64::new(0),
        };
        let hello = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": APP, "version": crate::VERSION },
        });
        let (_, session) = tools.ask("initialize", hello).await?;
        tools.session = session;
        Ok(tools)
    }

    /// The result of one request, and the session it belongs to.
    async fn ask(&self, method: &str, params: Value) -> Result<(Value, String), Failure> {
        let id = self.asked.fetch_add(1, Ordering::Relaxed);
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let lost = |error: &dyn std::fmt::Display| self.server.unreachable(error);
        let mut request = Request::post("/mcp")
            .header(header::HOST, self.server.host())
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(APP_HEADER, APP);
        if !self.session.is_empty() {
            request = request.header(SESSION_HEADER, &self.session);
        }
        let request = request
            .body(Full::new(Bytes::from(message.to_string())))
            .map_err(|error| lost(&error))?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(self.server.connect().await?))
            .await
            .map_err(|error| lost(&error))?;
        let connection = tokio::spawn(connection);
        let answered = async {
            let response = sender
                .send_request(request)
                .await
                .map_err(|error| lost(&error))?;
            let (parts, body) = response.into_parts();
            let session = parts.headers.get(SESSION_HEADER);
            let session = session.and_then(|session| session.to_str().ok());
            let session = session.unwrap_or_default().to_owned();
            let body = Limited::new(body, MAX_ANSWER_BYTES)
                .collect()
                .await
                .map_err(|error| lost(&error))?
                .to_bytes();
            Ok((parts.status, session, body))
        };
        let answered = answered.await;
        connection.abort();
        let (status, session, body) = answered?;
        match answer_in(&body) {
            Some(Answer {
                error: Some(error), ..
            }) => Err(Failure::new(format!(
                "The server refused the request: {}",
                error
                    .message
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            ))),
            Some(Answer {
                result: Some(result),
                ..
            }) => Ok((result, session)),
            _ => Err(lost(&format!("it answered with status {status}"))),
        }
    }

    /// Calls a tool and reads what it answers.
    pub(super) async fn call<T: DeserializeOwned>(
        &self,
        tool: &str,
        arguments: Value,
    ) -> Result<T, Failure> {
        let unexpected = |error: serde_json::Error| {
            Failure::new(format!(
                "The server's answer to {tool} is not what this program expects: {error}. \
                 Is one of them older?"
            ))
        };
        let params = json!({ "name": tool, "arguments": arguments });
        let (result, _) = self.ask("tools/call", params).await?;
        let called: Called = serde_json::from_value(result).map_err(unexpected)?;
        if called.is_error {
            return Err(refusal(called.content));
        }
        serde_json::from_value(called.structured_content).map_err(unexpected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_from_json_and_from_a_stream() {
        let plain = br#"{"jsonrpc":"2.0","id":1,"result":{"a":1}}"#;
        assert_eq!(answer_in(plain).unwrap().result.unwrap()["a"], 1);
        let stream = b": still there\n\nevent: message\n\
            data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n\
            data: {\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":1,\"message\":\"No\"}}\n\n";
        assert_eq!(answer_in(stream).unwrap().error.unwrap().message, "No");
        assert!(answer_in(b"<html>").is_none());
    }

    #[test]
    fn a_refusal_is_told_in_its_sentence() {
        let part = |text: &str| {
            vec![Part {
                text: text.to_owned(),
            }]
        };
        assert_eq!(
            refusal(part(r#"{"code":"x","message":"No such thread."}"#)).says,
            "No such thread."
        );
        assert_eq!(refusal(part("Plain words")).says, "Plain words");
        assert_eq!(refusal(Vec::new()).says, "The tool call failed.");
    }
}
