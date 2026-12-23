//! Types of `packages/contracts/src/remoteAccess.ts`.

use serde::{Serialize, Deserialize, Deserializer};
use serde::de::Error as _;
#[allow(unused_imports)]
use crate::*;
use crate::check::{self, Rule};

string_enum! {
pub enum AdvertisedEndpointHostedHttpsCompatibility {
Compatible = "compatible",
MixedContentBlocked = "mixed-content-blocked",
RequiresConfiguration = "requires-configuration",
Unknown = "unknown",
}
}

string_enum! {
pub enum AdvertisedEndpointProviderKind {
Core = "core",
PrivateNetwork = "private-network",
Tunnel = "tunnel",
Manual = "manual",
}
}

string_enum! {
pub enum AdvertisedEndpointReachability {
Loopback = "loopback",
Lan = "lan",
PrivateNetwork = "private-network",
Public = "public",
}
}

string_enum! {
pub enum AdvertisedEndpointSource {
DesktopCore = "desktop-core",
DesktopAddon = "desktop-addon",
Server = "server",
User = "user",
}
}

string_enum! {
pub enum AdvertisedEndpointStatus {
Available = "available",
Unavailable = "unavailable",
Unknown = "unknown",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisedEndpoint {
#[serde(deserialize_with = "de_string")]
pub id: String,
#[serde(deserialize_with = "de_string")]
pub label: String,
pub provider: AdvertisedEndpointProvider,
#[serde(deserialize_with = "de_string")]
pub http_base_url: String,
#[serde(deserialize_with = "de_string")]
pub ws_base_url: String,
pub reachability: AdvertisedEndpointReachability,
pub compatibility: AdvertisedEndpointCompatibility,
pub source: AdvertisedEndpointSource,
pub status: AdvertisedEndpointStatus,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub is_default: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisedEndpointProvider {
#[serde(deserialize_with = "de_string")]
pub id: String,
#[serde(deserialize_with = "de_string")]
pub label: String,
pub kind: AdvertisedEndpointProviderKind,
pub is_addon: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisedEndpointCompatibility {
pub hosted_https_app: AdvertisedEndpointHostedHttpsCompatibility,
pub desktop_app: AdvertisedEndpointCompatibilityDesktopApp,
}

string_enum! {
pub enum AdvertisedEndpointCompatibilityDesktopApp {
Compatible = "compatible",
Unknown = "unknown",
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

fn check_option_string(v: &mut Option<String>) -> check::Checked {
if let Some(x0) = v.as_mut() {
check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
}
Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
let mut value = <Option<String>>::deserialize(d)?;
check_option_string(&mut value).map_err(D::Error::custom)?;
Ok(value)
}
