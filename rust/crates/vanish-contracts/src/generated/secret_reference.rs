//! Types of `packages/contracts/src/secretReference.ts`.

use crate::check::{self, Rule};
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretReference {
    pub provider: SecretProviderId,
    #[serde(deserialize_with = "de_string")]
    pub reference: String,
}

text_newtype!(
    SecretProviderId,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(64),
        Rule::Pattern("^[a-zA-Z0-9][a-zA-Z0-9_-]*$")
    ]
);

pub type SecretProviderSlug = String;

pub type SecretReferencePath = String;

fn check_string(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(1024),
            Rule::Pattern("^[^\\r\\n]+$"),
        ],
    )?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
