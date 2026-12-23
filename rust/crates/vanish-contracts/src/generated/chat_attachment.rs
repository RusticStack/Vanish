//! Types of `packages/contracts/src/chatAttachment.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotSource {
    pub kind: lit::SnapShot,
    pub captured_at: String,
    #[serde(deserialize_with = "de_string")]
    pub app_name: String,
    #[serde(deserialize_with = "de_string_2")]
    pub window_title: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub accessible_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessibility: Option<SnapShotAccessibility>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub app_identifier: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub app_icon_data_url: Option<String>,
}

tagged_union! {
pub enum SnapShotAccessibility: "format" {
FlatText(SnapShotAccessibilityFlatText) = Some("flat-text"),
ElementTree(Box<SnapShotAccessibilityElementTree>) = Some("element-tree"),
}
check custom::accessibility;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotAccessibilityFlatText {
    pub format: lit::FlatText,
    #[serde(deserialize_with = "de_string_3")]
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotAccessibilityElementTree {
    pub format: lit::ElementTree,
    pub coordinate_space: lit::CapturedImage,
    pub image_size: SnapShotAccessibilityElementTreeImageSize,
    pub truncated: bool,
    pub root: SnapShotAccessibilityNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotAccessibilityElementTreeImageSize {
    #[serde(deserialize_with = "de_u64")]
    pub width: u64,
    #[serde(deserialize_with = "de_u64")]
    pub height: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotAccessibilityNode {
    #[serde(deserialize_with = "de_string_4")]
    pub role: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub value: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub description: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub bounds: Option<SnapShotAccessibilityNodeBounds>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub state: Option<SnapShotAccessibilityNodeState>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub actions: Option<Vec<String>>,
    #[serde(deserialize_with = "de_vec_snap_shot_accessibility_node")]
    pub children: Vec<SnapShotAccessibilityNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotAccessibilityNodeBounds {
    #[serde(deserialize_with = "de_u64_2")]
    pub x: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub y: u64,
    #[serde(deserialize_with = "de_u64")]
    pub width: u64,
    #[serde(deserialize_with = "de_u64")]
    pub height: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotAccessibilityNodeState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<SnapShotAccessibilityNodeStateChecked>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
}

string_enum! {
pub enum SnapShotAccessibilityNodeStateChecked {
On = "on",
Off = "off",
Mixed = "mixed",
}
}

tagged_union! {
pub enum ChatAttachment: "type" {
Image(Box<ChatImageAttachment>) = Some("image"),
File(ChatFileAttachment) = Some("file"),
}
other Unknown(ChatUnknownAttachment);
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatImageAttachment {
    pub r#type: lit::Image,
    #[serde(deserialize_with = "de_string_5")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string_6")]
    pub mime_type: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SnapShotSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatUnknownAttachment {
    #[serde(deserialize_with = "de_string_7")]
    pub r#type: String,
    #[serde(deserialize_with = "de_string_5")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string_4")]
    pub mime_type: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentChatFileAttachment {
    pub r#type: lit::File,
    #[serde(deserialize_with = "de_string_5")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string_4")]
    pub mime_type: String,
    #[serde(deserialize_with = "de_u64_4")]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PastedTextAttachmentSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PastedTextAttachmentSource {
    #[serde(rename = "_tag")]
    pub tag: lit::PastedText,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistChatAttachmentsError {
    #[serde(rename = "_tag")]
    pub tag: lit::PersistChatAttachmentsError,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistChatAttachmentsInput {
    pub thread_id: ThreadId,
    pub message_id: MessageId,
    pub attachments: Vec<UploadChatImageAttachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadChatImageAttachment {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_7"
    )]
    pub id: Option<String>,
    pub r#type: lit::Image,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string_6")]
    pub mime_type: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub size_bytes: u64,
    #[serde(deserialize_with = "de_string_8")]
    pub data_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SnapShotSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistChatAttachmentsResult {
    pub attachments: Vec<ChatAttachment>,
}

pub type ChatAttachmentId = String;

pub type UploadChatAttachment = UploadChatImageAttachment;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(255)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::Max(1000)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(32000)])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(255)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(100000),
                Rule::Pattern("(?i)^data:image/png;base64,"),
            ],
        )?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(32000)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(100)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(1000)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(8000)])?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_6(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(2000)])?;
    }
    Ok(())
}

fn de_option_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 32)?;
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank, Rule::Max(100)])?;
        }
    }
    Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_snap_shot_accessibility_node(v: &mut [SnapShotAccessibilityNode]) -> check::Checked {
    check::max_items(v.len(), 10000)?;
    Ok(())
}

fn de_vec_snap_shot_accessibility_node<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<SnapShotAccessibilityNode>, D::Error> {
    let mut value = <Vec<SnapShotAccessibilityNode>>::deserialize(d)?;
    check_vec_snap_shot_accessibility_node(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(128),
            Rule::Pattern("(?i)^[a-z0-9_-]+$"),
        ],
    )?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(100),
            Rule::Pattern("(?i)^image/"),
        ],
    )?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_3(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(10485760.0)])?;
    Ok(())
}

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(50),
            Rule::Custom(custom::not_known_attachment_type),
        ],
    )?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_4(v: &mut u64) -> check::Checked {
    check::int(
        *v,
        &[
            Rule::SafeInt,
            Rule::Ge(0.0),
            Rule::Ge(1.0),
            Rule::Le(52428800.0),
        ],
    )?;
    Ok(())
}

fn de_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_7(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(128),
                Rule::Pattern("(?i)^[a-z0-9_-]+$"),
            ],
        )?;
    }
    Ok(())
}

fn de_option_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_8(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(14000000)])?;
    Ok(())
}

fn de_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
