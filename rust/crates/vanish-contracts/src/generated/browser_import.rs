//! Types of `packages/contracts/src/browserImport.ts`.

use crate::check::{self, Rule};
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum BrowserImportFailureReason {
NotInstalled = "notInstalled",
NeedsKeychainApproval = "needsKeychainApproval",
KeychainItemMissing = "keychainItemMissing",
NeedsFullDiskAccess = "needsFullDiskAccess",
BrowserRunning = "browserRunning",
UnsupportedPlatform = "unsupportedPlatform",
KeychainUnavailable = "keychainUnavailable",
UnknownSource = "unknownSource",
UnknownSourceProfile = "unknownSourceProfile",
SessionUnavailable = "sessionUnavailable",
ProfileNotSaved = "profileNotSaved",
ProfileLimitReached = "profileLimitReached",
ReadFailed = "readFailed",
}
}

string_enum! {
pub enum BrowserImportSourceId {
Chrome = "chrome",
Chromium = "chromium",
Edge = "edge",
Brave = "brave",
Vivaldi = "vivaldi",
Opera = "opera",
Arc = "arc",
Helium = "helium",
Firefox = "firefox",
Zen = "zen",
Safari = "safari",
}
}

string_enum! {
pub enum BrowserImportUnavailableReason {
NotInstalled = "notInstalled",
NeedsKeychainApproval = "needsKeychainApproval",
KeychainItemMissing = "keychainItemMissing",
NeedsFullDiskAccess = "needsFullDiskAccess",
BrowserRunning = "browserRunning",
UnsupportedPlatform = "unsupportedPlatform",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserImportInput {
    pub source_id: BrowserImportSourceId,
    #[serde(deserialize_with = "de_string")]
    pub source_profile_directory: String,
    #[serde(deserialize_with = "de_string_2")]
    pub target_profile_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserImportResult {
    #[serde(deserialize_with = "de_i64")]
    pub imported: i64,
    #[serde(deserialize_with = "de_i64")]
    pub skipped: i64,
    pub skipped_domains: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserImportSource {
    pub id: BrowserImportSourceId,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
    pub profiles: Vec<BrowserImportSourceProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<BrowserImportUnavailableReason>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserImportSourceProfile {
    #[serde(deserialize_with = "de_string")]
    pub directory: String,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub cookie_count: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopPreviewImportCookiesInputSchema {
    #[serde(deserialize_with = "de_string_3")]
    pub environment_id: String,
    pub source_id: BrowserImportSourceId,
    #[serde(deserialize_with = "de_string")]
    pub source_profile_directory: String,
    #[serde(deserialize_with = "de_string_2")]
    pub target_profile_id: String,
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(64),
            Rule::Pattern("^[^\\p{Cc}]+$"),
        ],
    )?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_i64(v: &mut i64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt])?;
    Ok(())
}

fn de_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let mut value = <i64>::deserialize(d)?;
    check_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_i64(v: &mut Option<i64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt])?;
    }
    Ok(())
}

fn de_option_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let mut value = <Option<i64>>::deserialize(d)?;
    check_option_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
