//! What an RPC method is.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Method;

/// Whether a method answers once or streams values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RpcKind {
    Unary,
    /// The output type is the type of one streamed value.
    Stream,
}

/// The types of one RPC method.
pub trait Rpc {
    const METHOD: Method;
    type Input: DeserializeOwned + Serialize;
    type Output: DeserializeOwned + Serialize;
    type Error: DeserializeOwned + Serialize + std::error::Error;
}
