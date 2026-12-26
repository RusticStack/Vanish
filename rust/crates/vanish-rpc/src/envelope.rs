//! The Effect RPC envelopes as they are on the wire, in JSON.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize, Serializer};
use serde_json::value::RawValue;

/// An encoded JSON value. Payloads pass through this crate without being interpreted.
pub type Json = Box<RawValue>;

/// The id of one request, kept as the JSON text it arrived as so it is echoed unchanged.
///
/// Our client sends numbers; strings are accepted too.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RequestId(Repr);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Repr {
    Number(u64),
    Raw(Arc<str>),
}

impl RequestId {
    pub(crate) fn number(id: u64) -> Self {
        Self(Repr::Number(id))
    }

    pub(crate) fn as_u64(&self) -> Option<u64> {
        match &self.0 {
            Repr::Number(id) => Some(*id),
            Repr::Raw(text) => text.parse().ok(),
        }
    }

    /// `None` unless `raw` is a JSON string or number.
    fn from_raw(raw: &RawValue) -> Option<Self> {
        let text = raw.get();
        if let Some(id) = parse_canonical_u64(text) {
            return Some(Self(Repr::Number(id)));
        }
        text.starts_with(|c: char| c == '"' || c == '-' || c.is_ascii_digit())
            .then(|| Self(Repr::Raw(text.into())))
    }

    fn write_json(&self, out: &mut String) {
        match &self.0 {
            Repr::Number(id) => push_u64(out, *id),
            Repr::Raw(text) => out.push_str(text),
        }
    }

    fn json_len(&self) -> usize {
        match &self.0 {
            Repr::Number(_) => 20,
            Repr::Raw(text) => text.len(),
        }
    }
}

fn parse_canonical_u64(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }
    let mut value = 0_u64;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    Some(value)
}

fn push_u64(out: &mut String, mut value: u64) {
    let mut digits = [0_u8; 20];
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    if let Ok(text) = std::str::from_utf8(&digits[at..]) {
        out.push_str(text);
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Repr::Number(id) => write!(f, "{id}"),
            Repr::Raw(text) => f.write_str(text),
        }
    }
}

impl Serialize for RequestId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Repr::Number(id) => serializer.serialize_u64(*id),
            // The text was checked to be a JSON string or number when the id was made.
            Repr::Raw(text) => match serde_json::from_str::<&RawValue>(text) {
                Ok(raw) => raw.serialize(serializer),
                Err(error) => Err(serde::ser::Error::custom(error)),
            },
        }
    }
}

/// One reason a request failed, as in Effect's `Cause`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "_tag")]
pub enum Cause {
    /// A failure the method declares.
    Fail { error: Json },
    /// A bug or an unexpected error.
    Die {
        /// The encoded defect: a string, or `{"name", "message"}` for an error.
        defect: Json,
    },
    Interrupt {
        /// The fiber that cancelled it. Only Effect peers set a meaningful value.
        #[serde(rename = "fiberId")]
        fiber_id: Option<i64>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "_tag")]
pub enum Exit {
    /// The result of a call. Streams end with `null`.
    Success { value: Json },
    Failure {
        /// Why. Effect may report several reasons at once.
        cause: Vec<Cause>,
    },
}

impl Exit {
    /// A successful result. A value that cannot be encoded becomes a defect.
    #[must_use]
    pub fn success<T: Serialize + ?Sized>(value: &T) -> Self {
        match serde_json::value::to_raw_value(value) {
            Ok(value) => Self::Success { value },
            Err(error) => Self::die(format!("failed to encode response: {error}")),
        }
    }

    /// The success of a method that returns nothing, and the end of a stream.
    #[must_use]
    pub fn void() -> Self {
        Self::Success { value: null() }
    }

    /// A declared failure. An error that cannot be encoded becomes a defect.
    #[must_use]
    pub fn fail<E: Serialize + ?Sized>(error: &E) -> Self {
        match serde_json::value::to_raw_value(error) {
            Ok(error) => Self::Failure {
                cause: vec![Cause::Fail { error }],
            },
            Err(encode) => Self::die(format!("failed to encode response: {encode}")),
        }
    }

    /// An unexpected failure described by `message`.
    #[must_use]
    pub fn die(message: impl AsRef<str>) -> Self {
        Self::Failure {
            cause: vec![Cause::Die {
                defect: string(message.as_ref()),
            }],
        }
    }

    /// The answer for a method the server does not have.
    #[must_use]
    pub fn unknown_tag(tag: &str) -> Self {
        Self::die(format!("Unknown request tag: {tag}"))
    }

    pub(crate) fn interrupted() -> Self {
        Self::Failure {
            cause: vec![Cause::Interrupt { fiber_id: Some(0) }],
        }
    }
}

pub(crate) fn null() -> Json {
    RawValue::NULL.to_owned()
}

pub(crate) fn string_or_value(value: &serde_json::Value) -> Json {
    serde_json::value::to_raw_value(value).unwrap_or_else(|_| null())
}

/// A JSON string. Encoding a `str` cannot fail, so the fallback is unreachable.
pub(crate) fn string(text: &str) -> Json {
    serde_json::value::to_raw_value(text).unwrap_or_else(|_| null())
}

/// A request as the server's handlers receive it.
#[derive(Debug)]
pub struct Request {
    pub id: RequestId,
    /// The method.
    pub tag: String,
    /// The encoded arguments.
    pub payload: Json,
}

#[derive(Debug)]
pub(crate) enum ClientMessage {
    Request(Request),
    Ack(RequestId),
    Interrupt(RequestId),
    Ping,
    Eof,
    /// Answered with a `Defect` frame carrying this text.
    Invalid(String),
}

#[derive(Debug)]
pub(crate) enum ServerMessage {
    Chunk { id: RequestId, values: Vec<Json> },
    Exit { id: RequestId, exit: Exit },
    Defect(Json),
    Pong,
}

pub(crate) const PING: &str = r#"{"_tag":"Ping"}"#;
pub(crate) const PONG: &str = r#"{"_tag":"Pong"}"#;

#[derive(Deserialize)]
struct Incoming<'a> {
    #[serde(rename = "_tag", borrow)]
    kind: Option<&'a RawValue>,
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    tag: Option<String>,
    payload: Option<Json>,
    #[serde(borrow)]
    headers: Option<&'a RawValue>,
    #[serde(rename = "requestId", borrow)]
    request_id: Option<&'a RawValue>,
    #[serde(borrow)]
    values: Option<Vec<&'a RawValue>>,
    #[serde(borrow)]
    exit: Option<IncomingExit<'a>>,
    defect: Option<Json>,
}

#[derive(Deserialize)]
struct IncomingExit<'a> {
    #[serde(rename = "_tag")]
    kind: &'a str,
    value: Option<Json>,
    cause: Option<Vec<IncomingCause<'a>>>,
}

#[derive(Deserialize)]
struct IncomingCause<'a> {
    #[serde(rename = "_tag")]
    kind: &'a str,
    error: Option<Json>,
    defect: Option<Json>,
    #[serde(rename = "fiberId")]
    fiber_id: Option<i64>,
}

/// A frame holds one envelope or an array of them.
fn envelopes(frame: &str) -> Result<Vec<&RawValue>, serde_json::Error> {
    if frame.trim_start().starts_with('[') {
        serde_json::from_str(frame)
    } else {
        serde_json::from_str(frame).map(|one| vec![one])
    }
}

/// Borrows common unescaped `_tag` names without parsing them again.
fn fast_tag(kind: Option<&RawValue>) -> Option<&'static str> {
    match kind?.get() {
        "\"Request\"" => Some("Request"),
        "\"Ack\"" => Some("Ack"),
        "\"Interrupt\"" => Some("Interrupt"),
        "\"Ping\"" => Some("Ping"),
        "\"Eof\"" => Some("Eof"),
        "\"Chunk\"" => Some("Chunk"),
        "\"Exit\"" => Some("Exit"),
        "\"Defect\"" => Some("Defect"),
        "\"Pong\"" => Some("Pong"),
        _ => None,
    }
}

/// The name a `_tag` has in Effect's "Unknown request tag" message.
fn tag_name(kind: Option<&RawValue>) -> String {
    kind.map_or_else(
        || "undefined".to_owned(),
        |raw| serde_json::from_str(raw.get()).unwrap_or_else(|_| raw.get().to_owned()),
    )
}

pub(crate) fn decode_client(frame: &str) -> Result<Vec<ClientMessage>, serde_json::Error> {
    if frame.trim_start().starts_with('{')
        && let Ok(raw) = serde_json::from_str::<&RawValue>(frame)
    {
        return Ok(vec![client_message(raw)]);
    }
    Ok(envelopes(frame)?.into_iter().map(client_message).collect())
}

fn client_message(raw: &RawValue) -> ClientMessage {
    let unknown = |tag: &str| ClientMessage::Invalid(format!("Unknown request tag: {tag}"));
    let Ok(incoming) = serde_json::from_str::<Incoming<'_>>(raw.get()) else {
        return unknown("undefined");
    };
    let bad_id = |id: Option<&RawValue>| {
        let shown = id.map_or("undefined", RawValue::get);
        ClientMessage::Invalid(format!("Invalid request id: {shown}"))
    };
    let request_id = || incoming.request_id.and_then(RequestId::from_raw);
    match fast_tag(incoming.kind) {
        Some("Request") => {
            let Some(id) = incoming.id.and_then(RequestId::from_raw) else {
                return bad_id(incoming.id);
            };
            // Read only to refuse what is no list of headers.
            let headers = incoming.headers.map_or("[]", RawValue::get);
            if headers != "[]" && serde_json::from_str::<Vec<(String, String)>>(headers).is_err() {
                return ClientMessage::Invalid("Invalid request headers".to_owned());
            }
            ClientMessage::Request(Request {
                id,
                tag: incoming.tag.unwrap_or_default(),
                payload: incoming.payload.unwrap_or_else(null),
            })
        }
        Some("Ack") => request_id().map_or_else(|| bad_id(incoming.request_id), ClientMessage::Ack),
        Some("Interrupt") => {
            request_id().map_or_else(|| bad_id(incoming.request_id), ClientMessage::Interrupt)
        }
        Some("Ping") => ClientMessage::Ping,
        Some("Eof") => ClientMessage::Eof,
        _ => unknown(&tag_name(incoming.kind)),
    }
}

pub(crate) enum DecodedServer {
    One(ServerMessage),
    Many(Vec<ServerMessage>),
}

/// Fails on anything the server cannot have meant.
pub(crate) fn decode_server(frame: &str) -> Result<DecodedServer, String> {
    // A single reply can hold an entire chat. Read it once. On malformed input
    // keep the frame parser's error and location, as for a batch.
    if frame.trim_start().starts_with('{')
        && let Ok(incoming) = serde_json::from_str(frame)
    {
        return server_message(incoming).map(DecodedServer::One);
    }
    envelopes(frame)
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|raw| {
            let incoming = serde_json::from_str(raw.get()).map_err(|error| error.to_string())?;
            server_message(incoming)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(DecodedServer::Many)
}

fn server_message(incoming: Incoming<'_>) -> Result<ServerMessage, String> {
    let id = || {
        incoming
            .request_id
            .and_then(RequestId::from_raw)
            .ok_or_else(|| "response without a request id".to_owned())
    };
    match fast_tag(incoming.kind) {
        Some("Chunk") => Ok(ServerMessage::Chunk {
            id: id()?,
            values: incoming
                .values
                .ok_or("chunk without values")?
                .into_iter()
                .map(RawValue::to_owned)
                .collect(),
        }),
        Some("Exit") => {
            let id = id()?;
            let exit = incoming.exit.ok_or("exit without a result")?;
            Ok(ServerMessage::Exit {
                id,
                exit: decode_exit(exit)?,
            })
        }
        Some("Defect") => Ok(ServerMessage::Defect(incoming.defect.unwrap_or_else(null))),
        Some("Pong") => Ok(ServerMessage::Pong),
        _ => Err(format!("unknown response tag: {}", tag_name(incoming.kind))),
    }
}

fn decode_exit(exit: IncomingExit<'_>) -> Result<Exit, String> {
    match exit.kind {
        // serde reads `"value":null` as an absent value.
        "Success" => Ok(Exit::Success {
            value: exit.value.unwrap_or_else(null),
        }),
        "Failure" => {
            let cause = exit
                .cause
                .ok_or("failure without a cause")?
                .into_iter()
                .map(|cause| match cause.kind {
                    "Fail" => Ok(Cause::Fail {
                        error: cause.error.unwrap_or_else(null),
                    }),
                    "Die" => Ok(Cause::Die {
                        defect: cause.defect.unwrap_or_else(null),
                    }),
                    "Interrupt" => Ok(Cause::Interrupt {
                        fiber_id: cause.fiber_id,
                    }),
                    other => Err(format!("unknown cause: {other}")),
                })
                .collect::<Result<_, _>>()?;
            Ok(Exit::Failure { cause })
        }
        other => Err(format!("unknown exit: {other}")),
    }
}

#[derive(Serialize)]
#[serde(tag = "_tag")]
pub(crate) enum Outgoing<'a> {
    Request {
        id: &'a RequestId,
        tag: &'a str,
        payload: &'a RawValue,
        headers: &'a [(String, String)],
    },
    Ack {
        #[serde(rename = "requestId")]
        request_id: &'a RequestId,
    },
    Interrupt {
        #[serde(rename = "requestId")]
        request_id: &'a RequestId,
    },
    Chunk {
        #[serde(rename = "requestId")]
        request_id: &'a RequestId,
        values: &'a [Json],
    },
    Exit {
        #[serde(rename = "requestId")]
        request_id: &'a RequestId,
        exit: &'a Exit,
    },
    Defect {
        defect: Json,
    },
}

impl Outgoing<'_> {
    /// Every field is a string or already encoded JSON, so encoding cannot fail. Were that to
    /// change, the peer gets a `Defect` frame.
    pub(crate) fn encode(&self) -> String {
        match self {
            Self::Chunk { request_id, values } => {
                let extra: usize = values.iter().map(|v| v.get().len() + 1).sum();
                let mut out = String::with_capacity(42 + request_id.json_len() + extra);
                out.push_str(r#"{"_tag":"Chunk","requestId":"#);
                request_id.write_json(&mut out);
                out.push_str(r#","values":["#);
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(value.get());
                }
                out.push_str("]}");
                out
            }
            Self::Exit {
                request_id,
                exit: Exit::Success { value },
            } => {
                let mut out = String::with_capacity(64 + request_id.json_len() + value.get().len());
                out.push_str(r#"{"_tag":"Exit","requestId":"#);
                request_id.write_json(&mut out);
                out.push_str(r#","exit":{"_tag":"Success","value":"#);
                out.push_str(value.get());
                out.push_str("}}");
                out
            }
            Self::Ack { request_id } => {
                let mut out = String::with_capacity(30 + request_id.json_len());
                out.push_str(r#"{"_tag":"Ack","requestId":"#);
                request_id.write_json(&mut out);
                out.push('}');
                out
            }
            Self::Interrupt { request_id } => {
                let mut out = String::with_capacity(36 + request_id.json_len());
                out.push_str(r#"{"_tag":"Interrupt","requestId":"#);
                request_id.write_json(&mut out);
                out.push('}');
                out
            }
            Self::Request {
                id,
                tag,
                payload,
                headers,
            } if headers.is_empty()
                && tag
                    .bytes()
                    .all(|b| (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\') =>
            {
                let mut out =
                    String::with_capacity(56 + id.json_len() + tag.len() + payload.get().len());
                out.push_str(r#"{"_tag":"Request","id":"#);
                id.write_json(&mut out);
                out.push_str(r#","tag":""#);
                out.push_str(tag);
                out.push_str(r#"","payload":"#);
                out.push_str(payload.get());
                out.push_str(r#","headers":[]}"#);
                out
            }
            Self::Defect { defect } => {
                let mut out = String::with_capacity(28 + defect.get().len());
                out.push_str(r#"{"_tag":"Defect","defect":"#);
                out.push_str(defect.get());
                out.push('}');
                out
            }
            _ => serde_json::to_string(self).unwrap_or_else(|error| {
                format!(
                    r#"{{"_tag":"Defect","defect":{}}}"#,
                    string(&error.to_string())
                )
            }),
        }
    }
}
