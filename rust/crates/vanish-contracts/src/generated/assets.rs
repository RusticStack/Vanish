use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetImageDimensions {
    #[serde(deserialize_with = "de_u64")]
    pub width: u64,
    #[serde(deserialize_with = "de_u64")]
    pub height: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AgentAttachmentCreateUploadUrlInputImage {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub r#type: Option<lit::Image>,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    pub mime_type: AgentAttachmentCreateUploadUrlInputImageMimeType,
    #[serde(deserialize_with = "de_u64_2")]
    pub size_bytes: u64,
}

string_enum! {
pub enum AgentAttachmentCreateUploadUrlInputImageMimeType {
ImageGif = "image/gif",
ImageJpeg = "image/jpeg",
ImagePng = "image/png",
ImageWebp = "image/webp",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceContextNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceContextNotFoundError,
    pub resource: AssetResource,
}

tagged_union! {
pub enum AssetResource: "_tag" {
MediaFile(AssetResourceMediaFile) = Some("media-file"),
DraftWorkspaceFile(AssetResourceDraftWorkspaceFile) = Some("draft-workspace-file"),
Attachment(AssetResourceAttachment) = Some("attachment"),
ToolOutputImage(AssetResourceToolOutputImage) = Some("tool-output-image"),
ProjectFavicon(AssetResourceProjectFavicon) = Some("project-favicon"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceMediaFile {
    #[serde(rename = "_tag")]
    pub tag: lit::MediaFile,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_3")]
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub disposition: Option<lit::Attachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceDraftWorkspaceFile {
    #[serde(rename = "_tag")]
    pub tag: lit::DraftWorkspaceFile,
    #[serde(deserialize_with = "de_string_3")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_3")]
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub disposition: Option<lit::Attachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceAttachment {
    #[serde(rename = "_tag")]
    pub tag: lit::Attachment,
    #[serde(deserialize_with = "de_string_4")]
    pub attachment_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub file_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub mime_type: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub disposition: Option<AssetResourceAttachmentDisposition>,
}

string_enum! {
pub enum AssetResourceAttachmentDisposition {
Inline = "inline",
Attachment = "attachment",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceToolOutputImage {
    #[serde(rename = "_tag")]
    pub tag: lit::ToolOutputImage,
    pub thread_id: ThreadId,
    pub item_id: TurnItemId,
    #[serde(deserialize_with = "de_u64_4")]
    pub index: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceProjectFavicon {
    #[serde(rename = "_tag")]
    pub tag: lit::ProjectFavicon,
    #[serde(deserialize_with = "de_string_3")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceContextResolutionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceContextResolutionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceRootNormalizationError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceRootNormalizationError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspacePathValidationError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspacePathValidationError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetPreviewTypeValidationError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetPreviewTypeValidationError,
    pub resource: AssetResource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceAssetInspectionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceAssetInspectionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceAssetNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceAssetNotFoundError,
    pub resource: AssetResource,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub checked_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceResolutionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceResolutionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetAttachmentNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetAttachmentNotFoundError,
    pub resource: AssetResource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetProjectFaviconResolutionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetProjectFaviconResolutionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetProjectFaviconInspectionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetProjectFaviconInspectionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetProjectFaviconNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetProjectFaviconNotFoundError,
    pub resource: AssetResource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetSigningKeyLoadError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetSigningKeyLoadError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetCreateUrlInput {
    pub resource: AssetResource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AssetCreateUrlResult {
    #[serde(deserialize_with = "de_string_7")]
    pub relative_url: String,
    #[serde(serialize_with = "json::numbers")]
    pub expires_at: f64,
}

tagged_union! {
pub enum AttachmentCreateUploadUrlInput: "type" {
Image(AgentAttachmentCreateUploadUrlInputImage) = Some("image") | None,
File(AttachmentCreateUploadUrlInputFile) = Some("file"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentCreateUploadUrlInputFile {
    pub r#type: lit::File,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string_2")]
    pub mime_type: String,
    #[serde(deserialize_with = "de_u64_5")]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentCreateUploadUrlResult {
    #[serde(deserialize_with = "de_string_4")]
    pub attachment_id: String,
    #[serde(deserialize_with = "de_string_8")]
    pub relative_url: String,
    #[serde(serialize_with = "json::numbers")]
    pub expires_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDeleteInput {
    #[serde(deserialize_with = "de_string_4")]
    pub attachment_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentUploadSigningKeyError {
    #[serde(rename = "_tag")]
    pub tag: lit::AttachmentUploadSigningKeyError,
    pub cause: Value,
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(255)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(
        *v,
        &[
            Rule::SafeInt,
            Rule::Ge(0.0),
            Rule::Ge(1.0),
            Rule::Le(10485760.0),
        ],
    )?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(100)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(4096)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(255)])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(100)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_4(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[
                Rule::NonBlank,
                Rule::Max(1024),
                Rule::Pattern("(?i)\\.(?:avif|gif|icns|ico|jpe?g|png|svg|webp)$"),
            ],
        )?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(16384),
            Rule::Custom(custom::asset_url_path),
        ],
    )?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_5(v: &mut u64) -> check::Checked {
    check::int(
        *v,
        &[
            Rule::SafeInt,
            Rule::Ge(0.0),
            Rule::Ge(1.0),
            Rule::Le(2147483648.0),
        ],
    )?;
    Ok(())
}

fn de_u64_5<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_8(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(4096),
            Rule::Custom(custom::upload_url_path),
        ],
    )?;
    Ok(())
}

fn de_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
