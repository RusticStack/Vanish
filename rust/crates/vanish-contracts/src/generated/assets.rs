//! Types of `packages/contracts/src/assets.ts`.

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetImageDimensions {
    #[serde(deserialize_with = "de_u64")]
    pub width: u64,
    #[serde(deserialize_with = "de_u64")]
    pub height: u64,
}

tagged_union! {
pub enum AgentAttachmentCreateUploadUrlInput: "type" {
Image(AgentAttachmentCreateUploadUrlInputImage) = Some("image") | None,
File(AgentAttachmentCreateUploadUrlInputFile) = Some("file"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAttachmentCreateUploadUrlInputFile {
    pub r#type: lit::File,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string_2")]
    pub mime_type: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub size_bytes: u64,
}

tagged_union! {
pub enum AssetAccessError: "_tag" {
AssetWorkspaceContextNotFoundError(AssetWorkspaceContextNotFoundError) = Some("AssetWorkspaceContextNotFoundError"),
AssetWorkspaceContextResolutionError(AssetWorkspaceContextResolutionError) = Some("AssetWorkspaceContextResolutionError"),
AssetWorkspaceRootNormalizationError(AssetWorkspaceRootNormalizationError) = Some("AssetWorkspaceRootNormalizationError"),
AssetWorkspacePathValidationError(AssetWorkspacePathValidationError) = Some("AssetWorkspacePathValidationError"),
AssetPreviewTypeValidationError(AssetPreviewTypeValidationError) = Some("AssetPreviewTypeValidationError"),
AssetWorkspaceAssetInspectionError(AssetWorkspaceAssetInspectionError) = Some("AssetWorkspaceAssetInspectionError"),
AssetWorkspaceAssetNotFoundError(AssetWorkspaceAssetNotFoundError) = Some("AssetWorkspaceAssetNotFoundError"),
AssetWorkspaceResolutionError(AssetWorkspaceResolutionError) = Some("AssetWorkspaceResolutionError"),
AssetAttachmentNotFoundError(AssetAttachmentNotFoundError) = Some("AssetAttachmentNotFoundError"),
AssetProjectFaviconResolutionError(AssetProjectFaviconResolutionError) = Some("AssetProjectFaviconResolutionError"),
AssetProjectFaviconInspectionError(AssetProjectFaviconInspectionError) = Some("AssetProjectFaviconInspectionError"),
AssetProjectFaviconNotFoundError(AssetProjectFaviconNotFoundError) = Some("AssetProjectFaviconNotFoundError"),
AssetGitHubMediaUrlValidationError(AssetSourceControlMediaUrlValidationError) = Some("AssetGitHubMediaUrlValidationError"),
AssetSigningKeyLoadError(AssetSigningKeyLoadError) = Some("AssetSigningKeyLoadError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceContextNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceContextNotFoundError,
    pub resource: AssetResource,
}

tagged_union! {
pub enum AssetResource: "_tag" {
WorkspaceFile(AssetResourceWorkspaceFile) = Some("workspace-file"),
MediaFile(AssetResourceMediaFile) = Some("media-file"),
DraftWorkspaceFile(AssetResourceDraftWorkspaceFile) = Some("draft-workspace-file"),
Attachment(AssetResourceAttachment) = Some("attachment"),
ToolOutputImage(AssetResourceToolOutputImage) = Some("tool-output-image"),
ProjectFavicon(AssetResourceProjectFavicon) = Some("project-favicon"),
NativeAppIcon(AssetResourceNativeAppIcon) = Some("native-app-icon"),
EnvironmentThemeBackground(AssetResourceEnvironmentThemeBackground) = Some("environment-theme-background"),
GithubMedia(AssetResourceGithubMedia) = Some("github-media"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceWorkspaceFile {
    #[serde(rename = "_tag")]
    pub tag: lit::WorkspaceFile,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_3")]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub host_only: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub render_intent: Option<lit::McpApp>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub mcp_app_document_id: Option<String>,
}

string_enum! {
pub enum AssetResourceAttachmentDisposition {
Inline = "inline",
Attachment = "attachment",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceToolOutputImage {
    #[serde(rename = "_tag")]
    pub tag: lit::ToolOutputImage,
    pub thread_id: ThreadId,
    pub item_id: TurnItemId,
    #[serde(deserialize_with = "de_u64_4")]
    pub index: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceNativeAppIcon {
    #[serde(rename = "_tag")]
    pub tag: lit::NativeAppIcon,
    pub app: NativeAppIconReference,
}

tagged_union! {
pub enum NativeAppIconReference: "_tag" {
ToolActivityNativeAppReference(ToolActivityNativeAppReference) = Some("app-id") | Some("display-name"),
AppPath(NativeAppIconReferenceAppPath) = Some("app-path"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeAppIconReferenceAppPath {
    #[serde(rename = "_tag")]
    pub tag: lit::AppPath,
    #[serde(deserialize_with = "de_string_3")]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceEnvironmentThemeBackground {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentThemeBackground,
    #[serde(deserialize_with = "de_string_5")]
    pub theme_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetResourceGithubMedia {
    #[serde(rename = "_tag")]
    pub tag: lit::GithubMedia,
    #[serde(deserialize_with = "de_string_3")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_6")]
    pub url: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub repository: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceContextResolutionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceContextResolutionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceRootNormalizationError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceRootNormalizationError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspacePathValidationError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspacePathValidationError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetPreviewTypeValidationError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetPreviewTypeValidationError,
    pub resource: AssetResource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceAssetInspectionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceAssetInspectionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetWorkspaceResolutionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetWorkspaceResolutionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetAttachmentNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetAttachmentNotFoundError,
    pub resource: AssetResource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetProjectFaviconResolutionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetProjectFaviconResolutionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetProjectFaviconInspectionError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetProjectFaviconInspectionError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetProjectFaviconNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetProjectFaviconNotFoundError,
    pub resource: AssetResource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetSourceControlMediaUrlValidationError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetGitHubMediaUrlValidationError,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetSigningKeyLoadError {
    #[serde(rename = "_tag")]
    pub tag: lit::AssetSigningKeyLoadError,
    pub resource: AssetResource,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetCreateUrlInput {
    pub resource: AssetResource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetCreateUrlResult {
    #[serde(deserialize_with = "de_string_7")]
    pub relative_url: String,
    #[serde(serialize_with = "json::numbers")]
    pub expires_at: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub source_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_dimensions: Option<AssetImageDimensions>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_7"
    )]
    pub file_revision: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_8"
    )]
    pub mcp_app_document_proof: Option<String>,
}

tagged_union! {
pub enum AttachmentCreateUploadUrlInput: "type" {
Image(AgentAttachmentCreateUploadUrlInputImage) = Some("image") | None,
File(AttachmentCreateUploadUrlInputFile) = Some("file"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentCreateUploadUrlResult {
    #[serde(deserialize_with = "de_string_4")]
    pub attachment_id: String,
    #[serde(deserialize_with = "de_string_8")]
    pub relative_url: String,
    #[serde(serialize_with = "json::numbers")]
    pub expires_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDeleteInput {
    #[serde(deserialize_with = "de_string_4")]
    pub attachment_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

fn check_u64_3(v: &mut u64) -> check::Checked {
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

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Uuid])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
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

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Custom(custom::theme_id)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(2048)])?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(512)])?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string_6(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(4096)])?;
    }
    Ok(())
}

fn de_option_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_7(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    }
    Ok(())
}

fn de_option_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_8(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_8(&mut value).map_err(D::Error::custom)?;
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
