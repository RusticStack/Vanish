//! Types of `packages/contracts/src/composerContext.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

text_newtype!(
    ComposerContextId,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(128),
        Rule::Pattern("(?i)^[a-z0-9_-]+$")
    ]
);

tagged_union! {
pub enum ComposerContextRecord: "kind" {
Image(Box<ImageContextRecord>) = Some("image"),
File(FileContextRecord) = Some("file"),
Terminal(TerminalContextRecord) = Some("terminal"),
Element(Box<ElementContextRecord>) = Some("element"),
PreviewAnnotation(Box<PreviewAnnotationContextRecord>) = Some("preview-annotation"),
ReviewComment(Box<ReviewCommentContextRecord>) = Some("review-comment"),
Mention(MentionContextRecord) = Some("mention"),
Skill(SkillContextRecord) = Some("skill"),
Thread(ThreadContextRecord) = Some("thread"),
Environment(EnvironmentContextRecord) = Some("environment"),
Response(Box<ResponseContextRecord>) = Some("response"),
}
other Unknown(UnknownContextRecord);
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::Image,
    #[serde(deserialize_with = "de_string_2")]
    pub attachment_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
    #[serde(deserialize_with = "de_string_4")]
    pub mime_type: String,
    #[serde(deserialize_with = "de_u64")]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SnapShotSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::File,
    #[serde(deserialize_with = "de_string_2")]
    pub attachment_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
    #[serde(deserialize_with = "de_string_4")]
    pub mime_type: String,
    #[serde(deserialize_with = "de_u64")]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct TerminalContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::Terminal,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_label: String,
    #[serde(deserialize_with = "de_u64")]
    pub line_start: u64,
    #[serde(deserialize_with = "de_u64")]
    pub line_end: u64,
    #[serde(deserialize_with = "de_string_5")]
    pub text: String,
}
checked!(TerminalContextRecord, check_terminal_context_record);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::Element,
    #[serde(deserialize_with = "de_string_6")]
    pub page_url: String,
    #[serde(deserialize_with = "de_option_string")]
    pub page_title: Option<String>,
    #[serde(deserialize_with = "de_string_3")]
    pub tag_name: String,
    #[serde(deserialize_with = "de_option_string")]
    pub selector: Option<String>,
    #[serde(deserialize_with = "de_string_7")]
    pub html_preview: String,
    #[serde(deserialize_with = "de_option_string")]
    pub component_name: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub source: Option<ElementContextSource>,
    #[serde(deserialize_with = "de_string_7")]
    pub styles: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementContextSource {
    #[serde(deserialize_with = "de_option_string")]
    pub function_name: Option<String>,
    #[serde(deserialize_with = "de_option_string")]
    pub file_name: Option<String>,
    #[serde(deserialize_with = "de_option_u64")]
    pub line_number: Option<u64>,
    #[serde(deserialize_with = "de_option_u64")]
    pub column_number: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAnnotationContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::PreviewAnnotation,
    #[serde(deserialize_with = "de_string_6")]
    pub annotation_id: String,
    #[serde(deserialize_with = "de_string_6")]
    pub page_url: String,
    #[serde(deserialize_with = "de_option_string")]
    pub page_title: Option<String>,
    #[serde(deserialize_with = "de_string_7")]
    pub comment: String,
    #[serde(deserialize_with = "de_string_6")]
    pub target_summary: String,
    #[serde(deserialize_with = "de_vec_string")]
    pub style_changes: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_element_context_details"
    )]
    pub elements: Option<Vec<ElementContextDetails>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub element_ids: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub region_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub stroke_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_preview_annotation_context_re"
    )]
    pub style_change_details: Option<Vec<PreviewAnnotationContextRecordStyleChangeDetailsItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub screenshot_context_id: Option<ComposerContextId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementContextDetails {
    #[serde(deserialize_with = "de_string_6")]
    pub page_url: String,
    #[serde(deserialize_with = "de_option_string")]
    pub page_title: Option<String>,
    #[serde(deserialize_with = "de_string_3")]
    pub tag_name: String,
    #[serde(deserialize_with = "de_option_string")]
    pub selector: Option<String>,
    #[serde(deserialize_with = "de_string_7")]
    pub html_preview: String,
    #[serde(deserialize_with = "de_option_string")]
    pub component_name: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub source: Option<ElementContextSource>,
    #[serde(deserialize_with = "de_string_7")]
    pub styles: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAnnotationContextRecordStyleChangeDetailsItem {
    #[serde(deserialize_with = "de_string_6")]
    pub target_id: String,
    #[serde(deserialize_with = "de_option_string")]
    pub selector: Option<String>,
    #[serde(deserialize_with = "de_string_6")]
    pub property: String,
    #[serde(deserialize_with = "de_string_7")]
    pub previous_value: String,
    #[serde(deserialize_with = "de_string_7")]
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct ReviewCommentContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::ReviewComment,
    #[serde(deserialize_with = "de_string_8")]
    pub section_id: String,
    #[serde(deserialize_with = "de_string_6")]
    pub section_title: String,
    #[serde(deserialize_with = "de_string_9")]
    pub file_path: String,
    #[serde(deserialize_with = "de_u64")]
    pub start_index: u64,
    #[serde(deserialize_with = "de_u64")]
    pub end_index: u64,
    #[serde(deserialize_with = "de_string_6")]
    pub range_label: String,
    #[serde(deserialize_with = "de_string_10")]
    pub text: String,
    #[serde(deserialize_with = "de_string_11")]
    pub diff: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub fence_language: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pull_request: Option<PullRequestContextMetadata>,
}
checked!(
    ReviewCommentContextRecord,
    check_review_comment_context_record
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestContextMetadata {
    #[serde(deserialize_with = "de_u64_2")]
    pub number: u64,
    #[serde(deserialize_with = "de_string_6")]
    pub title: String,
    #[serde(deserialize_with = "de_string_6")]
    pub url: String,
    #[serde(deserialize_with = "de_string_6")]
    pub head_branch: String,
    #[serde(deserialize_with = "de_string_6")]
    pub base_branch: String,
    pub state: ChangeRequestState,
    pub is_draft: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MentionContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::Mention,
    #[serde(deserialize_with = "de_string_9")]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::Skill,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::Thread,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::Environment,
    pub environment_id: EnvironmentId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub kind: lit::Response,
    pub citation: AssistantCitation,
    pub item_id: TurnItemId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_response_context_record_subag"
    )]
    pub subagents: Option<Vec<ResponseContextRecordSubagentsItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseContextRecordSubagentsItem {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnknownContextRecord {
    pub version: lit::N1,
    pub context_id: ComposerContextId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(deserialize_with = "de_string_12")]
    pub kind: String,
    #[serde(deserialize_with = "de_value")]
    pub payload: Value,
}

text_newtype!(
    ComposerContextReferenceId,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(128),
        Rule::Pattern("(?i)^[a-z0-9_-]+$")
    ]
);

tagged_union! {
pub enum KnownComposerContextRecord: "kind" {
Image(Box<ImageContextRecord>) = Some("image"),
File(FileContextRecord) = Some("file"),
Terminal(TerminalContextRecord) = Some("terminal"),
Element(Box<ElementContextRecord>) = Some("element"),
PreviewAnnotation(Box<PreviewAnnotationContextRecord>) = Some("preview-annotation"),
ReviewComment(Box<ReviewCommentContextRecord>) = Some("review-comment"),
Mention(MentionContextRecord) = Some("mention"),
Skill(SkillContextRecord) = Some("skill"),
Thread(ThreadContextRecord) = Some("thread"),
Environment(EnvironmentContextRecord) = Some("environment"),
Response(Box<ResponseContextRecord>) = Some("response"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationMessageContext {
    pub version: lit::N1,
    #[serde(deserialize_with = "de_vec_composer_context_record")]
    pub records: Vec<ComposerContextRecord>,
}

pub type ComposerContextKind = String;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(200)])?;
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
            Rule::Max(128),
            Rule::Pattern("(?i)^[a-z0-9_-]+$"),
        ],
    )?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(255)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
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

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(64000)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_terminal_context_record(v: &TerminalContextRecord) -> check::Checked {
    custom::line_range(v.line_start, v.line_end)?;
    Ok(())
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(2048)])?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(2048)])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(8000)])?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_string(v: &mut [String]) -> check::Checked {
    check::max_items(v.len(), 200)?;
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Max(2048)])?;
    }
    Ok(())
}

fn de_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_element_context_details(
    v: &mut Option<Vec<ElementContextDetails>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 50)?;
    }
    Ok(())
}

fn de_option_vec_element_context_details<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ElementContextDetails>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_element_context_details(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 50)?;
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Max(2048)])?;
        }
    }
    Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_preview_annotation_context_re(
    v: &mut Option<Vec<PreviewAnnotationContextRecordStyleChangeDetailsItem>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 200)?;
    }
    Ok(())
}

fn de_option_vec_preview_annotation_context_re<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<PreviewAnnotationContextRecordStyleChangeDetailsItem>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_preview_annotation_context_re(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_8(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(4096)])?;
    Ok(())
}

fn de_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_9(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(2048)])?;
    Ok(())
}

fn de_string_9<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_10(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(16000)])?;
    Ok(())
}

fn de_string_10<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_10(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_11(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(32000)])?;
    Ok(())
}

fn de_string_11<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_11(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(64)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_review_comment_context_record(v: &ReviewCommentContextRecord) -> check::Checked {
    custom::index_range(v.start_index, v.end_index)?;
    Ok(())
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_response_context_record_subag(
    v: &mut Option<Vec<ResponseContextRecordSubagentsItem>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 20)?;
    }
    Ok(())
}

fn de_option_vec_response_context_record_subag<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ResponseContextRecordSubagentsItem>>, D::Error> {
    let mut value = <Option<Vec<ResponseContextRecordSubagentsItem>>>::deserialize(d)?;
    check_option_vec_response_context_record_subag(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_12(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern("^[a-z][a-z0-9-]{0,39}$"),
            Rule::Custom(custom::not_known_context_kind),
        ],
    )?;
    Ok(())
}

fn de_string_12<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_12(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_value(v: &mut Value) -> check::Checked {
    custom::unknown_payload(v)?;
    Ok(())
}

fn de_value<'de, D: Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
    let mut value = <Value>::deserialize(d)?;
    check_value(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_composer_context_record(v: &mut [ComposerContextRecord]) -> check::Checked {
    check::max_items(v.len(), 200)?;

    custom::unique_context_ids(v)?;
    Ok(())
}

fn de_vec_composer_context_record<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ComposerContextRecord>, D::Error> {
    let mut value = custom::composer_context_records(d)?;
    check_vec_composer_context_record(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
