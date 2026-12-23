//! The Effect RPC envelopes, as `RpcSerialization.layerJson` puts them on the wire.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize, Serializer};
use serde_json::value::RawValue;

/// An encoded JSON value. Payloads pass through this crate without being interpreted.
pub type Json = Box<RawValue>;

/// The id of one request, kept as the JSON text it arrived as so it is echoed unchanged.
///
/// The TypeScript client sends numbers; strings are accepted too.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RequestId(Arc<str>);

impl RequestId {
    pub(crate) fn number(id: u64) -> Self {
        Self(id.to_string().into())
    }

    pub(crate) fn as_u64(&self) -> Option<u64> {
        self.0.parse().ok()
    }

    /// The id as JSON text.
    #[must_use]
    pub fn as_json(&self) -> &str {
        &self.0
    }

    /// `None` unless `raw` is a JSON string or number.
    fn from_raw(raw: &RawValue) -> Option<Self> {
        let text = raw.get();
        text.starts_with(|c: char| c == '"' || c == '-' || c.is_ascii_digit())
            .then(|| Self(text.into()))
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for RequestId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // The text was checked to be a JSON string or number when the id was made.
        match serde_json::from_str::<&RawValue>(&self.0) {
            Ok(raw) => raw.serialize(serializer),
            Err(error) => Err(serde::ser::Error::custom(error)),
        }
    }
}

/// One reason a request failed, as in Effect's `Cause`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "_tag")]
pub enum Cause {
    /// A failure the method declares.
    Fail {
        /// The encoded error.
        error: Json,
    },
    /// A bug or an unexpected error.
    Die {
        /// The encoded defect: a string, or `{"name", "message"}` for an error.
        defect: Json,
    },
    /// The request was cancelled.
    Interrupt {
        /// The fiber that cancelled it. Only Effect peers set a meaningful value.
        #[serde(rename = "fiberId")]
        fiber_id: Option<i64>,
    },
}

/// How a request ended.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "_tag")]
pub enum Exit {
    /// The result of a call. Streams end with `null`.
    Success {
        /// The encoded result.
        value: Json,
    },
    /// The request failed.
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

    /// The answer the TypeScript server gives for a method it does not have.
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
    /// The id the client chose.
    pub id: RequestId,
    /// The method.
    pub tag: String,
    /// The encoded arguments.
    pub payload: Json,
    /// Headers the client attached to this request.
    pub headers: Vec<(String, String)>,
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

/// The name a `_tag` has in Effect's "Unknown request tag" message.
fn tag_name(kind: Option<&RawValue>) -> String {
    kind.map_or_else(
        || "undefined".to_owned(),
        |raw| serde_json::from_str(raw.get()).unwrap_or_else(|_| raw.get().to_owned()),
    )
}

pub(crate) fn decode_client(frame: &str) -> Result<Vec<ClientMessage>, serde_json::Error> {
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
    match tag_name(incoming.kind).as_str() {
        "Request" => {
            let Some(id) = incoming.id.and_then(RequestId::from_raw) else {
                return bad_id(incoming.id);
            };
            let headers = match incoming.headers {
                Some(headers) => serde_json::from_str(headers.get()),
                None => Ok(Vec::new()),
            };
            match headers {
                Ok(headers) => ClientMessage::Request(Request {
                    id,
                    tag: incoming.tag.unwrap_or_default(),
                    payload: incoming.payload.unwrap_or_else(null),
                    headers,
                }),
                Err(_) => ClientMessage::Invalid("Invalid request headers".to_owned()),
            }
        }
        "Ack" => request_id().map_or_else(|| bad_id(incoming.request_id), ClientMessage::Ack),
        "Interrupt" => {
            request_id().map_or_else(|| bad_id(incoming.request_id), ClientMessage::Interrupt)
        }
        "Ping" => ClientMessage::Ping,
        "Eof" => ClientMessage::Eof,
        other => unknown(other),
    }
}

/// Fails on anything the server cannot have meant.
pub(crate) fn decode_server(frame: &str) -> Result<Vec<ServerMessage>, String> {
    envelopes(frame)
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(server_message)
        .collect()
}

fn server_message(raw: &RawValue) -> Result<ServerMessage, String> {
    let incoming: Incoming<'_> =
        serde_json::from_str(raw.get()).map_err(|error| error.to_string())?;
    let id = || {
        incoming
            .request_id
            .and_then(RequestId::from_raw)
            .ok_or_else(|| "response without a request id".to_owned())
    };
    match tag_name(incoming.kind).as_str() {
        "Chunk" => Ok(ServerMessage::Chunk {
            id: id()?,
            values: incoming
                .values
                .ok_or("chunk without values")?
                .into_iter()
                .map(RawValue::to_owned)
                .collect(),
        }),
        "Exit" => {
            let id = id()?;
            let exit = incoming.exit.ok_or("exit without a result")?;
            Ok(ServerMessage::Exit {
                id,
                exit: decode_exit(exit)?,
            })
        }
        "Defect" => Ok(ServerMessage::Defect(incoming.defect.unwrap_or_else(null))),
        "Pong" => Ok(ServerMessage::Pong),
        other => Err(format!("unknown response tag: {other}")),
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
    /// change, the peer gets a `Defect` frame, as it does from the TypeScript server.
    pub(crate) fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|error| {
            format!(
                r#"{{"_tag":"Defect","defect":{}}}"#,
                string(&error.to_string())
            )
        })
    }
}
