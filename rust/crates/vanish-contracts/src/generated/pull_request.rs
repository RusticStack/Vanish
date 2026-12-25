use crate::check::{self, Rule};
use crate::de;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum PullRequestChecksState {
Passing = "passing",
Failing = "failing",
Pending = "pending",
}
}

string_enum! {
pub enum PullRequestMergeability {
Mergeable = "mergeable",
Conflicting = "conflicting",
Unknown = "unknown",
}
}

string_enum! {
pub enum PullRequestReviewDecision {
Approved = "approved",
ChangesRequested = "changes-requested",
ReviewRequired = "review-required",
}
}

string_enum! {
pub enum PullRequestState {
Open = "open",
Closed = "closed",
Merged = "merged",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestActor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_bot: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub login: String,
    #[serde(deserialize_with = "de::required")]
    pub name: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub avatar_url: Option<String>,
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
