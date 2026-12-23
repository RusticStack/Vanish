//! The checks the schemas run that no shared rule covers.

use std::collections::HashSet;

use serde::Deserialize as _;
use serde_json::Value;
use url::Url;

use crate::check::{Checked, Invalid, js_trim, require, utf16_len};
use crate::*;

pub(crate) fn mcp_server_name(name: &str) -> Checked {
    require(
        !matches!(name, "t3-code" | "t3-code-direct"),
        format!("\"{name}\" is reserved for T3 Code."),
    )
}

pub(crate) fn not_local_host(id: &str) -> Checked {
    require(id != "local", "The local host id is reserved.")
}

pub(crate) fn single_line(value: &str) -> Checked {
    require(
        !value.chars().any(char::is_control),
        "A thread tag must be a single line of text.",
    )
}

pub(crate) fn non_empty(value: &str) -> Checked {
    require(!value.is_empty(), "expected a non-empty string")
}

pub(crate) fn not_known_attachment_type(kind: &str) -> Checked {
    require(
        !matches!(kind, "image" | "file"),
        "A known attachment type must decode in full.",
    )
}

pub(crate) fn not_known_context_kind(kind: &str) -> Checked {
    require(
        !<ComposerContextRecord as de::Tagged>::knows(Some(kind)),
        "A known kind must decode in full.",
    )
}

pub(crate) fn theme_id(value: &str) -> Checked {
    let mut bytes = value.bytes();
    let first = bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    require(
        first
            && value.len() <= 48
            && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !matches!(value, "system" | "light" | "dark"),
        "expected a custom theme id",
    )
}

fn is_word(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// `/api/assets/<token>/<file>` without a segment that leaves the folder.
pub(crate) fn asset_url_path(value: &str) -> Checked {
    let ok = value
        .strip_prefix("/api/assets/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(token, file)| {
            let lowered = file.to_ascii_lowercase().replace("%2e", ".");
            is_word(token)
                && !matches!(token, "." | "..")
                && !file.is_empty()
                && !matches!(lowered.as_str(), "." | "..")
                && !file.contains(|c| matches!(c, '/' | '\\' | '?' | '#') || check::is_js_space(c))
        });
    require(ok, "expected an asset URL path")
}

pub(crate) fn upload_url_path(value: &str) -> Checked {
    let ok = value
        .strip_prefix("/api/attachments/upload/")
        .is_some_and(|token| is_word(token) && !matches!(token, "." | ".."));
    require(ok, "expected an attachment upload URL path")
}

fn parse_url(value: &str) -> Result<Url, Invalid> {
    Url::parse(value).map_err(|_| Invalid("expected a URL".into()))
}

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

pub(crate) fn http_url(value: &str) -> Checked {
    require(is_web(&parse_url(value)?), "expected an http(s) URL")
}

pub(crate) fn secret_request_url(value: &str) -> Checked {
    let url = parse_url(value)?;
    require(is_web(&url) && url.has_host(), "expected an http(s) URL")
}

pub(crate) fn api_base_url(value: &str) -> Checked {
    let url = parse_url(value)?;
    require(
        is_web(&url)
            && url.username().is_empty()
            && url.password().is_none_or(str::is_empty)
            && url.query().is_none_or(str::is_empty)
            && url.fragment().is_none_or(str::is_empty),
        "expected an http(s) URL without credentials, query or fragment",
    )
}

pub(crate) fn https_url(value: &str) -> Checked {
    let ok = js_trim(value)
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        && js_trim(value)[8..]
            .chars()
            .next()
            .is_some_and(|c| c != '/' && !check::is_js_space(c));
    require(ok, "expected an https URL")
}

pub(crate) fn iso_with_offset(value: &str) -> Checked {
    require(
        is_iso_with_offset(value),
        "Expected an ISO date and time with an offset.",
    )
}

/// `YYYY-MM-DDTHH:MM[:SS[.f]]` then `Z` or `±HH:MM`, on a real day, in the years 0000-9999.
fn is_iso_with_offset(value: &str) -> bool {
    let field = |range: std::ops::Range<usize>| -> Option<u32> {
        let text = value.get(range)?;
        text.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| text.parse().ok())?
    };
    let (Some(year), Some(month), Some(day)) = (field(0..4), field(5..7), field(8..10)) else {
        return false;
    };
    let offset = if value.ends_with('Z') {
        1
    } else {
        let tail = value.len().checked_sub(6).and_then(|at| value.get(at..));
        match tail.map(str::as_bytes) {
            Some([b'+' | b'-', a, b, b':', c, d])
                if [a, b, c, d].iter().all(|b| b.is_ascii_digit()) =>
            {
                6
            }
            _ => return false,
        }
    };
    let time = value.get(11..value.len() - offset).unwrap_or_default();
    let time_ok = match time.as_bytes() {
        [_, _, b':', minute, _, rest @ ..] => {
            field(11..13).is_some_and(|hour| hour <= 23)
                && (b'0'..=b'5').contains(minute)
                && field(14..16).is_some()
                && match rest {
                    [] => true,
                    [b':', second, unit, fraction @ ..] => {
                        (b'0'..=b'5').contains(second)
                            && unit.is_ascii_digit()
                            && match fraction {
                                [] => true,
                                [b'.', digits @ ..] => {
                                    !digits.is_empty() && digits.iter().all(u8::is_ascii_digit)
                                }
                                _ => false,
                            }
                    }
                    _ => false,
                }
        }
        _ => false,
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    // The offset may move the instant out of the four-digit years the server stores.
    let in_range = DateTimeUtc::parse(value).is_some_and(|parsed| {
        (-62_167_219_200_000..253_402_300_800_000).contains(&parsed.epoch_millis())
    });
    value.get(4..5) == Some("-")
        && value.get(7..8) == Some("-")
        && value.get(10..11) == Some("T")
        && time_ok
        && (1..=days).contains(&day)
        && in_range
}

/// A webhook key template: at least one `{{body.x}}`, `{{headers.x}}`, `{{query.x}}` or
/// `{{request}}`, and no stray braces.
pub(crate) fn webhook_dedupe_template(template: &str) -> Checked {
    require(
        is_dedupe_template(template),
        "Expected at least one request placeholder ({{body.<path>}}, {{headers.<name>}}, {{query.<name>}} or {{request}}), such as {{body.id}}.",
    )
}

fn is_placeholder(expression: &str) -> bool {
    let expression = js_trim(expression);
    if expression == "request" {
        return true;
    }
    let mut segments = expression.split('.');
    matches!(segments.next(), Some("body" | "headers" | "query"))
        && segments.all(|segment| !segment.trim_start_matches(check::is_js_space).is_empty())
}

fn is_dedupe_template(template: &str) -> bool {
    let mut remainder = String::new();
    let mut placeholders = 0;
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        let body = &rest[open + 2..];
        let end = body.find(['{', '}']);
        match end {
            Some(end) if body[end..].starts_with("}}") => {
                if !is_placeholder(&body[..end]) {
                    return false;
                }
                placeholders += 1;
                remainder.push_str(&rest[..open]);
                rest = &body[end + 2..];
            }
            _ => {
                remainder.push_str(&rest[..open + 1]);
                rest = &rest[open + 1..];
            }
        }
    }
    remainder.push_str(rest);
    placeholders > 0 && !remainder.contains("{{") && !remainder.contains("}}")
}

pub(crate) fn citation(start: u64, end: u64, text: &str) -> Checked {
    require(
        end > start && !js_trim(text).is_empty(),
        "A citation needs a non-empty selection.",
    )
}

pub(crate) fn turn_count_range(from: u64, to: u64) -> Checked {
    require(
        from <= to,
        "fromTurnCount must be less than or equal to toTurnCount",
    )
}

pub(crate) fn line_range(start: u64, end: u64) -> Checked {
    require(
        end >= start,
        "The last line must not come before the first.",
    )
}

pub(crate) fn index_range(start: u64, end: u64) -> Checked {
    require(
        end >= start,
        "The end index must not come before the start.",
    )
}

pub(crate) fn idle_below_session(idle: u64, session: u64) -> Checked {
    require(
        idle < session,
        "Idle minutes must be smaller than session minutes.",
    )
}

pub(crate) fn remote_or_local_policy(remote: bool, local: bool) -> Checked {
    require(
        !(remote && local),
        "expected a policy with either `remote` or its own `settings` and `limits`, not both",
    )
}

pub(crate) fn recovery_update(has_change: bool) -> Checked {
    require(
        has_change,
        "A recovery update must include autoResume or snooze.",
    )
}

pub(crate) fn unique_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Checked {
    let mut seen = HashSet::new();
    let mut ids = ids;
    require(
        ids.all(|id| seen.insert(id)),
        "Device host ids must be unique.",
    )
}

pub(crate) fn unique_field_names<'a>(names: impl Iterator<Item = &'a str>) -> Checked {
    let mut seen = HashSet::new();
    let mut names = names;
    require(
        names.all(|name| seen.insert(name)),
        "Field names must be unique.",
    )
}

pub(crate) fn unique_context_ids(records: &[ComposerContextRecord]) -> Checked {
    let mut seen = HashSet::new();
    require(
        records
            .iter()
            .all(|record| seen.insert(record.context_id())),
        "Context ids must be unique.",
    )
}

pub(crate) fn viewport_area(width: u64, height: u64) -> Checked {
    require(
        width.saturating_mul(height) <= 3840 * 2160,
        "Viewport area must not exceed 8294400 pixels.",
    )
}

pub(crate) fn max_theme_colors(count: usize) -> Checked {
    require(count <= 48, "expected at most 48 colors")
}

pub(crate) fn url_or_target(url: bool, target: bool) -> Checked {
    require(url != target, "Provide exactly one of url or target.")
}

pub(crate) fn open_tab(has_tab: bool, reuse: Option<bool>) -> Checked {
    require(
        !(has_tab && reuse == Some(false)),
        "tabId cannot be combined with reuseExistingTab=false.",
    )
}

pub(crate) fn resize(input: &PreviewAutomationResizeInput) -> Checked {
    let preset = input.preset.is_some();
    let width = input.width.is_some();
    require(
        width == input.height.is_some(),
        "Custom dimensions require both width and height.",
    )?;
    match input.mode {
        PreviewAutomationResizeInputMode::Fill => {
            return require(
                !preset && !width && input.orientation.is_none(),
                "Fill mode does not accept a preset, dimensions, or orientation.",
            );
        }
        PreviewAutomationResizeInputMode::Freeform => require(
            width && !preset && input.orientation.is_none(),
            "Freeform mode requires width and height and does not accept a preset or orientation.",
        )?,
        PreviewAutomationResizeInputMode::Preset => require(
            preset && !width,
            "Preset mode requires a preset and does not accept custom dimensions.",
        )?,
    }
    let area = input
        .width
        .zip(input.height)
        .map_or(0, |(width, height)| width.saturating_mul(height));
    require(
        area <= 3840 * 2160,
        "Custom viewport area must not exceed 8294400 pixels.",
    )
}

pub(crate) fn pointer_target(selector: bool, locator: bool, x: bool, y: bool) -> Checked {
    require(x == y, "Coordinates require both x and y.")?;
    require(
        usize::from(selector) + usize::from(locator) + usize::from(x) == 1,
        "Provide exactly one target.",
    )
}

pub(crate) fn one_selector(selector: bool, locator: bool) -> Checked {
    require(
        selector != locator,
        "Provide exactly one of selector or locator.",
    )
}

pub(crate) fn at_most_one_selector(selector: bool, locator: bool) -> Checked {
    require(
        !(selector && locator),
        "Provide at most one of selector or locator.",
    )
}

pub(crate) fn scroll(selector: bool, locator: bool, delta: bool) -> Checked {
    at_most_one_selector(selector, locator)?;
    require(delta, "Provide deltaX or deltaY.")
}

pub(crate) fn wait_condition(selector: bool, locator: bool, text: bool, url: bool) -> Checked {
    at_most_one_selector(selector, locator)?;
    require(
        selector || locator || text || url,
        "Provide at least one wait condition.",
    )
}

pub(crate) fn settings_present(present: bool) -> Checked {
    require(
        present,
        "CompactServerConfig must include settings or sparseSettings.",
    )
}

pub(crate) fn shortcut_modifier(modified: bool) -> Checked {
    require(modified, "Snapshot shortcut requires a modifier.")
}

pub(crate) fn plain_write(phase: Option<&TerminalWriteInputBracketedPaste>, data: &str) -> Checked {
    require(
        (phase == Some(&TerminalWriteInputBracketedPaste::Abort)) == data.is_empty(),
        "Only an aborted write may be empty.",
    )
}

pub(crate) fn rename_has_title(action: &ThreadMetadataMcpAction, title: bool) -> Checked {
    require(
        (*action == ThreadMetadataMcpAction::Rename) == title,
        "rename requires title; regenerate_title does not accept one.",
    )
}

const MAX_ACCESSIBILITY_NODES: usize = 10_000;
const MAX_ACCESSIBILITY_CHARS: usize = 32_000;

pub(crate) fn accessibility(value: &SnapShotAccessibility) -> Checked {
    let SnapShotAccessibility::ElementTree(tree) = value else {
        return Ok(());
    };
    let mut nodes = 0;
    let mut stack = vec![&tree.root];
    while let Some(node) = stack.pop() {
        nodes += 1;
        require(
            nodes <= MAX_ACCESSIBILITY_NODES,
            "Accessibility trees must not exceed 10000 nodes.",
        )?;
        stack.extend(&node.children);
    }
    let serialized =
        serde_json::to_string(value).map_err(|error| Invalid(error.to_string().into()))?;
    require(
        utf16_len(&serialized) <= MAX_ACCESSIBILITY_CHARS,
        "Accessibility trees must not exceed 32000 serialized characters.",
    )
}

/// The limits of one message or question response.
pub(crate) fn attachment_limits(attachments: &[ChatAttachment]) -> Checked {
    require(
        attachments.len() <= 100,
        "You can attach up to 100 files per message or question response.",
    )?;
    let image_bytes = attachments
        .iter()
        .filter_map(|attachment| {
            let (is_image, mime_type, size) = match attachment {
                ChatAttachment::Image(image) => (true, &image.mime_type, image.size_bytes),
                ChatAttachment::File(file) => (false, &file.mime_type, file.size_bytes),
                ChatAttachment::Unknown(other) => (false, &other.mime_type, other.size_bytes),
            };
            let sent_as_image = matches!(
                mime_type.to_ascii_lowercase().as_str(),
                "image/gif" | "image/jpeg" | "image/png" | "image/webp"
            );
            (is_image || sent_as_image).then_some(size)
        })
        .fold(0_u64, u64::saturating_add);
    require(
        image_bytes <= 80 * 1024 * 1024,
        "Images can total up to 80 MiB per message or question response. Use smaller images or send fewer at once.",
    )
}

/// The whole-value limit on `payload` of a context record this build does not know.
/// The records of a message context: both limits apply before unreadable records are dropped.
pub(crate) fn composer_context_records<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ComposerContextRecord>, D::Error> {
    use serde::de::Error as _;

    let records = Vec::<Value>::deserialize(deserializer)?;
    let mut length = Utf16Length(0);
    serde_json::to_writer(&mut length, &records).map_err(D::Error::custom)?;
    if records.len() > 200 || length.0 > 16_000_000 {
        return Err(D::Error::custom(
            "expected at most 200 records and 16000000 serialized characters",
        ));
    }
    <crate::de::Readable<ComposerContextRecord>>::deserialize(Value::Array(records))
        .map(|readable| readable.0)
        .map_err(D::Error::custom)
}

/// Counts the UTF-16 length of the UTF-8 written to it.
struct Utf16Length(usize);

impl std::io::Write for Utf16Length {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes
            .iter()
            .map(|byte| match byte {
                0x80..=0xbf => 0,
                0xf0.. => 2,
                _ => 1,
            })
            .sum::<usize>();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn unknown_payload(payload: &Value) -> Checked {
    let serialized =
        serde_json::to_string(payload).map_err(|error| Invalid(error.to_string().into()))?;
    require(
        utf16_len(&serialized) <= 64_000,
        "expected at most 64000 serialized characters",
    )
}

/// An unknown kind of background task reads as a plain one.
pub(crate) fn orchestration_v2_pending_background_task_fallback(
    value: &Value,
) -> Result<OrchestrationV2PendingBackgroundTask, serde_json::Error> {
    use serde::Deserialize as _;

    // Every shared field must still be valid, even the ones that are then dropped.
    let task = OrchestrationV2PendingBackgroundTaskBackgroundTask::deserialize(&{
        let mut value = value.clone();
        value["kind"] = "background_task".into();
        value
    })?;
    Ok(OrchestrationV2PendingBackgroundTask::BackgroundTask(
        Box::new(OrchestrationV2PendingBackgroundTaskBackgroundTask {
            command: None,
            item_id: None,
            source_thread_id: None,
            native_item_id: None,
            awaited: None,
            needs_user_action: None,
            needs_user_action_at: None,
            ..task
        }),
    ))
}
