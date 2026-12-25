use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffError {
    #[serde(rename = "_tag")]
    pub tag: lit::ThreadHandoffError,
    pub reason: ThreadHandoffErrorReason,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum ThreadHandoffErrorReason {
NotFound = "not_found",
Refused = "refused",
Failed = "failed",
ProjectRequired = "project_required",
}
}
