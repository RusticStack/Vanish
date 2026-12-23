//! Types of `packages/contracts/src/assistantCitations.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct AssistantCitation {
    pub version: lit::N1,
    #[serde(deserialize_with = "de_environment_id")]
    pub environment_id: EnvironmentId,
    #[serde(deserialize_with = "de_thread_id")]
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_message_id")]
    pub message_id: MessageId,
    #[serde(deserialize_with = "de_string")]
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub comment: Option<String>,
    #[serde(deserialize_with = "de_u64")]
    pub start: u64,
    #[serde(deserialize_with = "de_u64")]
    pub end: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub prefix: String,
    #[serde(deserialize_with = "de_string_2")]
    pub suffix: String,
}
checked!(AssistantCitation, check_assistant_citation);

fn check_environment_id(v: &mut EnvironmentId) -> check::Checked {
    check::str_rules(v.as_str(), &[Rule::Max(4096)])?;
    Ok(())
}

fn de_environment_id<'de, D: Deserializer<'de>>(d: D) -> Result<EnvironmentId, D::Error> {
    let mut value = <EnvironmentId>::deserialize(d)?;
    check_environment_id(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_thread_id(v: &mut ThreadId) -> check::Checked {
    check::str_rules(v.as_str(), &[Rule::Max(4096)])?;
    Ok(())
}

fn de_thread_id<'de, D: Deserializer<'de>>(d: D) -> Result<ThreadId, D::Error> {
    let mut value = <ThreadId>::deserialize(d)?;
    check_thread_id(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_message_id(v: &mut MessageId) -> check::Checked {
    check::str_rules(v.as_str(), &[Rule::Max(4096)])?;
    Ok(())
}

fn de_message_id<'de, D: Deserializer<'de>>(d: D) -> Result<MessageId, D::Error> {
    let mut value = <MessageId>::deserialize(d)?;
    check_message_id(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(8000)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(8000)])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(
        *v,
        &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(9007199254740991.0)],
    )?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(32)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_assistant_citation(v: &AssistantCitation) -> check::Checked {
    custom::citation(v.start, v.end, &v.text)?;
    Ok(())
}
