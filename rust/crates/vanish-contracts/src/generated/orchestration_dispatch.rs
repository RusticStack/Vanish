//! Types of `packages/contracts/src/orchestrationDispatch.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationDispatchCommandError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationDispatchCommandError,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_thread_disposition:
        Option<OrchestrationDispatchCommandErrorBootstrapThreadDisposition>,
}

string_enum! {
pub enum OrchestrationDispatchCommandErrorBootstrapThreadDisposition {
Deleted = "deleted",
NotCreated = "not-created",
}
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
