//! The browser tools as agents call them: their inputs, what they answer and the words of their
//! failures. Names, descriptions and schemas are with the MCP server's other tools.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use vanish_contracts::PreviewAutomationControlReason as Reason;
use vanish_contracts::{
    BrowserNavigationTarget, EnvironmentId, PreviewAutomationActInputAction as Action,
    PreviewAutomationNavigateInput, PreviewAutomationOpenInput, PreviewAutomationOperation,
    PreviewAutomationSetColorSchemeInput, PreviewAutomationTabTargetInput, ThreadId,
};

use crate::agent::{Operation, Request};
use crate::error::OperationError;
use crate::manager::base36;
use crate::preview::Preview;
use crate::recording::MAX_BYTES;
use crate::text::{graphemes, prefix};

const TIMEOUT: Duration = Duration::from_secs(15);
/// The first tab may have to install the browser.
const OPEN_TIMEOUT: Duration = Duration::from_secs(660);
const RECORDING_STOP_TIMEOUT: Duration = Duration::from_secs(120);
const ICON_TIMEOUT: Duration = Duration::from_millis(500);
/// An operation may need this much longer to say what its timeout cut off.
const GRACE: Duration = Duration::from_secs(1);
const MAX_REASON: usize = 500;

/// Longer results are put into files by Claude Code, where the model does not see the locators.
const MAX_SNAPSHOT_BYTES: usize = 20_000;
const MAX_VISIBLE_TEXT: usize = 8_000;
const MAX_TREE: usize = 20_000;
/// The page's text and its tree both shrink to this before either gets shorter.
const TEXT_FLOOR: usize = 2_000;
const MAX_LOG_ENTRIES: usize = 40;
const MAX_LOG_TEXT: usize = 500;
const MAX_IDENTIFIER: usize = 2_048;

/// The agent that calls.
#[derive(Debug, Clone)]
pub struct ToolCaller {
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    /// The session of the agent's program. It owns the tabs it opens in this chat.
    pub session: String,
    /// How the names of this chat's attachments begin.
    pub attachments: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToolContent {
    Text(String),
    /// A PNG in base64.
    Image(String),
}

/// The answer to a call, in the parts of an MCP result.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolAnswer {
    pub content: Vec<ToolContent>,
    pub structured: Option<Value>,
    pub is_error: bool,
}

impl ToolAnswer {
    fn value(value: Value) -> Self {
        Self {
            content: vec![ToolContent::Text(value.to_string())],
            structured: Some(value),
            is_error: false,
        }
    }

    fn failure(failure: &Failure) -> Self {
        let message = failure.0.get("message").and_then(Value::as_str);
        Self {
            content: vec![ToolContent::Text(
                message.map_or_else(|| failure.0.to_string(), str::to_owned),
            )],
            structured: None,
            is_error: true,
        }
    }
}

/// A failure as the agent reads it.
#[derive(Debug)]
struct Failure(Value);

impl Failure {
    fn invalid(message: impl Into<String>) -> Self {
        Self(json!({
            "_tag": "OrchestratorMcpFailure",
            "code": "invalid_request",
            "message": message.into(),
        }))
    }
}

/// The tab each agent goes on in when it names none.
#[derive(Default)]
pub(crate) struct Current(Mutex<Tabs>);

#[derive(Default)]
struct Tabs {
    calls: u64,
    of: HashMap<String, CurrentTab>,
}

struct CurrentTab {
    thread: String,
    tab: Option<String>,
    /// The call that chose it: an older one that ends later does not count.
    call: u64,
}

impl Current {
    fn tabs(&self) -> std::sync::MutexGuard<'_, Tabs> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn begin(&self, agent: &str) -> (u64, Option<String>) {
        let mut tabs = self.tabs();
        tabs.calls += 1;
        let tab = tabs.of.get(agent).and_then(|current| current.tab.clone());
        (tabs.calls, tab)
    }

    /// Notes a tab, or none in place of `replacing`.
    fn set(&self, caller: &ToolCaller, call: u64, tab: Option<String>, replacing: Option<&str>) {
        let agent = caller.agent();
        let mut tabs = self.tabs();
        let known = tabs.of.get(&agent);
        let stale = known.is_some_and(|known| {
            known.call > call || replacing.is_some() && known.tab.as_deref() != replacing
        });
        if stale || known.is_none() && tab.is_none() {
            return;
        }
        tabs.of.insert(
            agent,
            CurrentTab {
                thread: caller.thread_id.to_string(),
                tab,
                call,
            },
        );
    }

    /// Forgets the agents of chats without tabs.
    pub(crate) fn forget(&self, keep: impl Fn(&str) -> bool) {
        self.tabs().of.retain(|_, current| keep(&current.thread));
    }
}

impl ToolCaller {
    /// Codex has one session for several chats, so the chat is part of the name.
    fn agent(&self) -> String {
        format!(
            "{}\0{}\0{}",
            self.environment_id, self.session, self.thread_id
        )
    }
}

/// What an operation was about, for its failure.
struct Context {
    kind: PreviewAutomationOperation,
    tab: Option<String>,
    timeout: Duration,
    selector: Option<(&'static str, usize)>,
}

fn control_message(reason: Reason) -> &'static str {
    match reason {
        Reason::AgentMismatch => {
            "This browser tab belongs to another agent session or a human. Open your own tab."
        }
        Reason::UnclaimedTab => {
            "This tab has no agent owner. Ask the user to close it in the browser panel."
        }
        Reason::HumanControl => {
            "A human controls this browser tab. Wait until they release control."
        }
        Reason::TabRequired => {
            "Multiple browser tabs belong to this session. Pass a tabId from preview_open or from the tabs listed by preview_status."
        }
        Reason::DialogPending => {
            "A browser dialog is pending. Read preview_status and resolve it with preview_dialog."
        }
        Reason::TabLimit => {
            "Too many server browser tabs are open. Close one with vanish_preview_close, or reuse a tabId from preview_status tabs."
        }
        Reason::Closed => "This browser tab is closed. Call preview_open.",
        Reason::Interrupted => {
            "Browser control changed. Take a fresh snapshot before trying again."
        }
    }
}

impl Context {
    #[allow(clippy::too_many_lines)]
    fn failure(&self, error: &OperationError) -> Failure {
        let operation = self.kind.as_str();
        let mut fields = Map::new();
        let mut set = |name: &str, value: Value| {
            fields.insert(name.to_owned(), value);
        };
        let detail = error.to_string();
        let selector = self.selector;
        let (tag, message) = match error {
            OperationError::Interrupted { reason, .. } => {
                set("reason", reason.as_str().into());
                (
                    "PreviewAutomationControlInterruptedError",
                    control_message(*reason).to_owned(),
                )
            }
            OperationError::Timeout {
                timeout_ms,
                reason,
                stages,
                ..
            } => {
                let whole = u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX);
                let timeout = timeout_ms.map_or(whole, |timeout| timeout.min(whole));
                set("timeoutMs", timeout.into());
                let mut message =
                    format!("Preview automation {operation} timed out after {timeout}ms.");
                if let Some(stages) = stages.as_ref().filter(|stages| !stages.is_empty()) {
                    let names: Vec<&str> = stages.iter().map(|stage| stage.as_str()).collect();
                    message.push_str(&format!(" Waiting for: {}.", names.join(", ")));
                    set("pendingStages", json!(names));
                }
                if let Some(reason) = reason {
                    message.push(' ');
                    message.push_str(prefix(reason, MAX_REASON));
                }
                ("PreviewAutomationTimeoutError", message)
            }
            OperationError::Selector { stale: true, .. } => {
                set("staleRef", true.into());
                (
                    "PreviewAutomationInvalidSelectorError",
                    "This element ref is stale. Navigation, dialogs, and new snapshots replace refs; take a fresh snapshot and use its refs.".to_owned(),
                )
            }
            OperationError::Selector { .. } => (
                "PreviewAutomationInvalidSelectorError",
                match selector {
                    Some((kind, length)) => {
                        let guidance = if kind == "locator" {
                            "Use aria-ref=<ref> from the latest snapshot or a Playwright role/text selector; put CSS in selector."
                        } else {
                            "selector takes CSS; use locator for aria-ref=<ref>, role, or text targets."
                        };
                        format!(
                            "Preview automation {operation} received an invalid {kind} ({length} characters). {guidance}"
                        )
                    }
                    None => format!(
                        "Preview automation {operation} received an invalid selector."
                    ),
                },
            ),
            OperationError::NotEditable(_) => (
                "PreviewAutomationTargetNotEditableError",
                match selector {
                    Some((kind, length)) => format!(
                        "Preview automation {operation} requires an editable {kind} ({length} characters)."
                    ),
                    None => {
                        format!("Preview automation {operation} requires an editable target.")
                    }
                },
            ),
            OperationError::NoTab(_) => (
                "PreviewAutomationTabNotFoundError",
                match &self.tab {
                    Some(tab) => format!(
                        "Preview tab {tab} was not found for {operation}. Omit tabId to use the current tab, or call preview_open."
                    ),
                    None => format!(
                        "No active preview tab was found for {operation}. Call preview_open first."
                    ),
                },
            ),
            OperationError::TooLarge { maximum, .. } => {
                set("maximumBytes", (*maximum).into());
                (
                    "PreviewAutomationResultTooLargeError",
                    format!(
                        "Preview automation {operation} produced a result larger than {maximum} bytes."
                    ),
                )
            }
            OperationError::RecordingTooLarge(_) => (
                "PreviewAutomationRecordingTooLargeError",
                "The recording exceeds 50 MiB. Make a shorter recording.".to_owned(),
            ),
            OperationError::UnknownProfile(_)
            | OperationError::NotRecording(_)
            | OperationError::Failed(_) => (
                "PreviewAutomationExecutionError",
                format!(
                    "Preview automation {operation} failed: {}",
                    prefix(&detail, MAX_REASON)
                ),
            ),
        };
        let mut failure = Map::new();
        failure.insert("_tag".to_owned(), tag.into());
        failure.insert("operation".to_owned(), operation.into());
        if let Some(tab) = &self.tab {
            failure.insert("tabId".to_owned(), tab.as_str().into());
        }
        failure.extend(fields);
        if !message.contains(prefix(&detail, MAX_REASON)) {
            failure.insert("cause".to_owned(), prefix(&detail, MAX_REASON).into());
        }
        failure.insert("message".to_owned(), message.into());
        Failure(Value::Object(failure))
    }
}

fn selector_of(input: &Value) -> Option<(&'static str, usize)> {
    ["locator", "selector"].into_iter().find_map(|kind| {
        let text = input.get(kind)?.as_str()?;
        Some((kind, text.encode_utf16().count()))
    })
}

fn read<T: DeserializeOwned>(input: Value) -> Result<T, Failure> {
    serde_json::from_value(input).map_err(|error| Failure::invalid(error.to_string()))
}

/// The fields a tool's input shares with the others.
struct Common {
    tab: Option<String>,
    timeout: Duration,
    selector: Option<(&'static str, usize)>,
}

impl Common {
    fn new(input: &Value) -> Result<Self, Failure> {
        let tab: PreviewAutomationTabTargetInput = read(match input.get("tabId") {
            Some(tab) => json!({ "tabId": tab }),
            None => json!({}),
        })?;
        Ok(Self {
            tab: tab.tab_id,
            timeout: input
                .get("timeoutMs")
                .and_then(Value::as_u64)
                .map_or(TIMEOUT, Duration::from_millis),
            selector: selector_of(input),
        })
    }
}

/// Which operation a tool's input asks for.
fn operation(tool: &str, mut input: Value) -> Result<(Common, Operation), Failure> {
    let mut common = Common::new(&input)?;
    let operation = match tool {
        "preview_status" => {
            common.timeout = TIMEOUT;
            Operation::Status
        }
        "preview_dialog" => Operation::Dialog(read(input)?),
        "preview_navigate" => {
            let input: PreviewAutomationNavigateInput = read(input)?;
            if input.url.is_some() == input.target.is_some() {
                return Err(Failure::invalid("Pass exactly one of `url` and `target`."));
            }
            Operation::Navigate(input)
        }
        "preview_resize" => Operation::Resize(read(input)?),
        "preview_set_appearance" => {
            let input: PreviewAutomationSetColorSchemeInput = read(input)?;
            Operation::SetColorScheme(input.color_scheme)
        }
        "preview_evaluate" => Operation::Evaluate(read(input)?),
        "preview_wait_for" => Operation::WaitFor(read(input)?),
        "preview_recording_start" => Operation::RecordingStart,
        "preview_recording_stop" => {
            common.timeout = RECORDING_STOP_TIMEOUT;
            Operation::RecordingStop
        }
        "preview_act" => {
            let action = input
                .as_object_mut()
                .and_then(|input| input.shift_remove("action"))
                .unwrap_or_default();
            let action: Action = read(action)?;
            // The flat schema offers modifiers to every action, which would do nothing.
            if input.get("modifiers").is_some() && action != Action::Press {
                return Err(Failure::invalid(format!(
                    "{} does not take modifiers; only press does.",
                    action.as_str()
                )));
            }
            match action {
                Action::Click => Operation::Click(read(input)?),
                Action::Type => Operation::Type(read(input)?),
                Action::Hover => Operation::Hover(read(input)?),
                Action::Select => Operation::Select(read(input)?),
                Action::Drag => Operation::Drag(read(input)?),
                Action::Upload => Operation::Upload(read(input)?),
                Action::Press => Operation::Press(read(input)?),
                Action::Scroll => Operation::Scroll(read(input)?),
            }
        }
        _ => return Err(Failure::invalid(format!("Tool '{tool}' not found"))),
    };
    Ok((common, operation))
}

impl Preview {
    /// Whether a tool only looks, so that a chat whose turn is over may still call it.
    #[must_use]
    pub fn tool_reads(tool: &str) -> bool {
        matches!(
            tool,
            "preview_status" | "preview_snapshot" | "preview_wait_for" | "vanish_preview_list"
        )
    }

    /// Answers a call of one of the browser tools.
    pub async fn tool(&self, caller: &ToolCaller, tool: &str, input: Value) -> ToolAnswer {
        let called = match tool {
            "preview_snapshot" => return self.snapshot(caller, &input).await,
            "preview_open" => self.open_tool(caller, input).await,
            "vanish_preview_list" => Ok(self.list_tool(caller, &input)),
            "vanish_preview_close" => self.close_tool(caller, &input).await,
            _ => self.other_tool(caller, tool, input).await,
        };
        match called {
            Ok(value) => ToolAnswer::value(value),
            Err(failure) => ToolAnswer::failure(&failure),
        }
    }

    /// Runs an operation in the named tab, or in the agent's current one, which it then becomes.
    async fn invoke(
        &self,
        caller: &ToolCaller,
        common: Common,
        operation: Operation,
    ) -> Result<(Value, Option<String>), Failure> {
        let current = &self.0.current;
        let agent = caller.agent();
        let (call, assigned) = current.begin(&agent);
        let explicit = common.tab.is_some();
        let tab = common.tab.clone().or(assigned);
        let mut context = Context {
            kind: operation.kind(),
            tab: tab.clone(),
            timeout: common.timeout,
            selector: common.selector,
        };
        let closes = matches!(operation, Operation::Close);
        let evaluates = matches!(operation, Operation::Evaluate(_));
        let request = Request {
            thread: caller.thread_id.to_string(),
            agent: Some(agent),
            tab: tab.clone(),
            explicit,
            timeout: common.timeout,
            attachments: caller.attachments.clone(),
        };
        let ran = tokio::time::timeout(common.timeout + GRACE, self.run(request, operation)).await;
        let result = ran.unwrap_or_else(|_| {
            Err(OperationError::Timeout {
                message: String::new(),
                timeout_ms: None,
                reason: None,
                stages: None,
            })
        });
        match result {
            Err(error) => {
                if matches!(error, OperationError::NoTab(_)) && !explicit {
                    // The agent did not name it, so its name says nothing, and it is gone.
                    if let Some(gone) = context.tab.take() {
                        current.set(caller, call, None, Some(&gone));
                    }
                }
                Err(context.failure(&error))
            }
            Ok(value) => {
                if closes {
                    if let Some(gone) = &tab {
                        current.set(caller, call, None, Some(gone));
                    }
                    return Ok((value, None));
                }
                // What a page returns names no tab of ours.
                let named = (!evaluates)
                    .then(|| value.get("tabId").and_then(Value::as_str))
                    .flatten()
                    .map(str::to_owned);
                if let Some(chosen) = named.clone().or(common.tab) {
                    current.set(caller, call, Some(chosen), None);
                }
                Ok((value, named.or(tab)))
            }
        }
    }

    /// The page a finished action was in, whose icon the chat shows.
    async fn icon(&self, caller: &ToolCaller, tab: Option<String>) -> Option<Value> {
        let request = Request {
            thread: caller.thread_id.to_string(),
            agent: Some(caller.agent()),
            explicit: tab.is_some(),
            tab,
            timeout: ICON_TIMEOUT,
            attachments: String::new(),
        };
        let status =
            tokio::time::timeout(ICON_TIMEOUT, self.run(request, Operation::Status)).await;
        let status = status.ok()?.ok()?;
        let url = status.get("url")?.as_str()?;
        let web = ["http://", "https://"]
            .iter()
            .any(|scheme| url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)));
        (web && url.len() <= 4096).then(|| json!({ "_tag": "website", "pageUrl": url }))
    }

    async fn other_tool(
        &self,
        caller: &ToolCaller,
        tool: &str,
        input: Value,
    ) -> Result<Value, Failure> {
        let (common, operation) = operation(tool, input)?;
        let shows_page = matches!(operation, Operation::Status | Operation::Navigate(_));
        let (value, tab) = self.invoke(caller, common, operation).await?;
        let mut answer = match (tool, value) {
            ("preview_evaluate", value) => json!({ "value": value }),
            (_, Value::Object(fields)) => Value::Object(fields),
            _ => json!({}),
        };
        if tool == "preview_recording_start" {
            answer["maxSizeBytes"] = MAX_BYTES.into();
        }
        if !shows_page && let Some(icon) = self.icon(caller, tab).await {
            answer["toolIcon"] = icon;
        }
        Ok(answer)
    }

    async fn open_tool(&self, caller: &ToolCaller, mut input: Value) -> Result<Value, Failure> {
        let mut common = Common::new(&input)?;
        common.timeout = OPEN_TIMEOUT;
        // Models often name a dev server in both fields; the target is the exact one.
        let target = input
            .as_object_mut()
            .and_then(|input| input.shift_remove("target"));
        let target = target.map(read::<BrowserNavigationTarget>).transpose()?;
        let mut open: PreviewAutomationOpenInput = read(input)?;
        if target.is_some() {
            open.url = None;
        }
        let (opened, tab) = self.invoke(caller, common, Operation::Open(open)).await?;
        let Some(target) = target else {
            return Ok(opened);
        };
        let navigate = PreviewAutomationNavigateInput {
            tab_id: tab.clone(),
            url: None,
            target: Some(target),
            readiness: None,
            timeout_ms: None,
        };
        let common = Common {
            tab,
            timeout: TIMEOUT,
            selector: None,
        };
        let (status, _) = self
            .invoke(caller, common, Operation::Navigate(navigate))
            .await?;
        Ok(status)
    }

    fn list_tool(&self, caller: &ToolCaller, input: &Value) -> Value {
        let number = |name: &str| {
            input
                .get(name)
                .and_then(Value::as_u64)
                .and_then(|number| usize::try_from(number).ok())
        };
        let start = number("cursor").unwrap_or(0);
        let end = start.saturating_add(number("limit").unwrap_or(20).clamp(1, 50));
        let list = self.list(caller.thread_id.as_str());
        let more = end < list.sessions.len();
        json!({
            "sessions": list.sessions.get(start..end.min(list.sessions.len())).unwrap_or_default(),
            "serverEpoch": list.server_epoch,
            "revision": list.revision,
            "nextCursor": more.then_some(end),
        })
    }

    async fn close_tool(&self, caller: &ToolCaller, input: &Value) -> Result<Value, Failure> {
        let common = Common::new(input)?;
        if common.tab.is_none() {
            return Err(Failure::invalid("Pass the `tabId` of the tab to close."));
        }
        self.invoke(caller, common, Operation::Close).await?;
        Ok(json!({}))
    }

    async fn snapshot(&self, caller: &ToolCaller, input: &Value) -> ToolAnswer {
        let wants = |name: &str| input.get(name).and_then(Value::as_bool) == Some(true);
        let (save, image) = (wants("save"), wants("includeImage"));
        let taken = async {
            let mut common = Common::new(input)?;
            common.timeout = TIMEOUT;
            let operation = Operation::Snapshot {
                pixels: save || image,
                full: save,
            };
            let (page, _) = self.invoke(caller, common, operation).await?;
            self.shown(page, save, image).await
        };
        taken.await.unwrap_or_else(|failure: Failure| {
            let field = |name: &str| failure.0.get(name).and_then(Value::as_str);
            let tag = field("_tag").unwrap_or("PreviewSnapshotError");
            let message = field("message").unwrap_or(tag);
            // Some programs show only the text and others only the fields.
            ToolAnswer {
                content: vec![ToolContent::Text(format!(
                    "Preview snapshot failed: {message}"
                ))],
                structured: Some(json!({
                    "error": {
                        "_tag": tag,
                        "operation": "snapshot",
                        "failureCount": 1,
                        "message": message,
                    },
                })),
                is_error: true,
            }
        })
    }

    async fn shown(&self, mut page: Value, save: bool, image: bool) -> Result<ToolAnswer, Failure> {
        let mut take = |field: &str, name: &str| {
            let picture = page.get_mut(field)?.as_object_mut()?;
            match picture.shift_remove(name)? {
                Value::String(data) => Some(data),
                _ => None,
            }
        };
        let png = take("screenshot", "data");
        let full = take("fullScreenshot", "data");
        let url = page
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let saved = match full.as_ref().or(png.as_ref()).filter(|_| save) {
            Some(png) => Some(self.save(&url, png).await?),
            None => None,
        };
        // Providers send pictures again with every later request, so only a wanted one is given.
        if let Some(path) = &saved
            && !image
        {
            return Ok(ToolAnswer::value(json!({
                "url": cut(&url, MAX_IDENTIFIER),
                "screenshotPath": path,
            })));
        }
        if let Some(fields) = page.as_object_mut() {
            fields.shift_remove("fullScreenshot");
            let size = fields.shift_remove("screenshot").unwrap_or_default();
            fields.insert(
                "screenshot".to_owned(),
                json!({
                    "mimeType": "image/png",
                    "width": size.get("width"),
                    "height": size.get("height"),
                }),
            );
            if let Some(path) = saved {
                fields.insert("screenshotPath".to_owned(), path.into());
            }
        }
        let (mut page, text, omitted) = bounded(page);
        let mut content = vec![
            ToolContent::Text(json!({ "url": cut(&url, MAX_IDENTIFIER) }).to_string()),
            ToolContent::Text(text),
        ];
        if !omitted.is_empty() {
            content.push(ToolContent::Text(format!(
                "Snapshot text was bounded. Omitted: {}.",
                omitted.join("; ")
            )));
            page["omitted"] = json!(omitted);
        }
        if let Some(png) = png.filter(|_| image) {
            content.push(ToolContent::Image(png));
        }
        Ok(ToolAnswer {
            content,
            structured: Some(page),
            is_error: false,
        })
    }

    async fn save(&self, url: &str, png: &str) -> Result<String, Failure> {
        let folder: &Path = &self.0.screenshots;
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|since| u64::try_from(since.as_millis()).ok())
            .unwrap_or_default();
        let unique = uuid::Uuid::new_v4().simple().to_string();
        let path = folder.join(format!(
            "browser-screenshot-{}-{}-{}.png",
            site_slug(url),
            base36(millis),
            prefix(&unique, 8)
        ));
        let written = async {
            let png = STANDARD.decode(png).map_err(std::io::Error::other)?;
            tokio::fs::create_dir_all(folder).await?;
            tokio::fs::write(&path, png).await
        };
        let shown = path.to_string_lossy().into_owned();
        match written.await {
            Ok(()) => Ok(shown),
            Err(error) => {
                tracing::warn!(%error, "a screenshot could not be saved");
                Err(Failure(json!({
                    "_tag": "PreviewScreenshotSaveError",
                    "message": format!("Could not save preview screenshot to {shown}."),
                })))
            }
        }
    }
}

/// The host of a page as part of a file name.
fn site_slug(url: &str) -> String {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    let mut slug = String::new();
    for letter in host.chars() {
        if letter.is_ascii_alphanumeric() {
            slug.push(letter);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(40);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() { "site" } else { slug }.to_owned()
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn cut(text: &str, limit: usize) -> String {
    if units(text) <= limit {
        text.to_owned()
    } else {
        format!("{}…", graphemes(text, limit))
    }
}

fn half(length: usize) -> usize {
    if length > TEXT_FLOOR {
        (length / 2).max(TEXT_FLOOR)
    } else {
        length / 2
    }
}

const LOGS: [(&str, &str); 3] = [
    ("consoleEntries", "console entries"),
    ("networkEntries", "network entries"),
    ("actionTimeline", "action timeline entries"),
];

/// Makes a page's description fit into one answer: the page, its text and what is missing.
fn bounded(mut page: Value) -> (Value, String, Vec<String>) {
    let mut omitted = Vec::new();
    let text_of = |page: &Value, name: &str| {
        page.get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (tree, visible) = (
        text_of(&page, "accessibilityTree"),
        text_of(&page, "visibleText"),
    );
    if let Some(page) = page.as_object_mut() {
        // Its place is after the other fields.
        page.shift_remove("accessibilityTree");
    }
    let mut long = false;
    for name in ["url", "title"] {
        let text = text_of(&page, name);
        long |= units(&text) > MAX_IDENTIFIER;
        page[name] = cut(&text, MAX_IDENTIFIER).into();
    }
    if long {
        omitted.push(format!(
            "url or title after {MAX_IDENTIFIER} characters"
        ));
    }
    let mut logs: Vec<Vec<Value>> = Vec::new();
    for (name, label) in LOGS {
        let mut entries = match page.get_mut(name).map(Value::take) {
            Some(Value::Array(entries)) => entries,
            _ => Vec::new(),
        };
        let older = entries.len().saturating_sub(MAX_LOG_ENTRIES);
        if older > 0 {
            omitted.push(format!("{older} older {label}"));
            entries.drain(..older);
        }
        let mut long = false;
        let fields = entries.iter_mut().filter_map(Value::as_object_mut);
        for field in fields.flat_map(Map::values_mut) {
            if let Value::String(text) = field
                && units(text) > MAX_LOG_TEXT
            {
                long = true;
                *text = cut(text, MAX_LOG_TEXT);
            }
        }
        if long {
            omitted.push(format!("{label} text after {MAX_LOG_TEXT} characters"));
        }
        logs.push(entries);
    }
    let whole: Vec<usize> = logs.iter().map(Vec::len).collect();
    let mut dropped = [0; LOGS.len()];
    let (visible_units, tree_units) = (units(&visible), units(&tree));
    let mut visible_left = visible_units.min(MAX_VISIBLE_TEXT);
    let mut tree_left = tree_units.min(MAX_TREE);
    let text = loop {
        page["accessibilityTree"] = cut(&tree, tree_left).into();
        page["visibleText"] = cut(&visible, visible_left).into();
        for ((name, _), entries) in LOGS.iter().zip(&logs) {
            page[*name] = Value::Array(entries.clone());
        }
        let text = page.to_string();
        if text.len() <= MAX_SNAPSHOT_BYTES {
            break text;
        }
        // The logs go first, their oldest entries before the others; the tree with its locators
        // goes last.
        let log = (0..logs.len())
            .rev()
            .find(|index| logs.get(*index).is_some_and(|entries| !entries.is_empty()));
        if let Some((entries, dropped)) =
            log.and_then(|index| Some((logs.get_mut(index)?, dropped.get_mut(index)?)))
        {
            let gone = entries.len() - entries.len() / 2;
            entries.drain(..gone);
            *dropped += gone;
        } else if visible_left > TEXT_FLOOR {
            visible_left = half(visible_left);
        } else if tree_left > TEXT_FLOOR {
            tree_left = half(tree_left);
        } else if visible_left > 0 {
            visible_left = half(visible_left);
        } else if tree_left > 0 {
            tree_left = half(tree_left);
        } else {
            break text;
        }
    };
    if visible_left < visible_units {
        omitted.push(format!(
            "visibleText after {visible_left} characters (use preview_evaluate for more)"
        ));
    }
    if tree_left < tree_units {
        omitted.push(format!("accessibilityTree after {tree_left} characters"));
    }
    for index in (0..LOGS.len()).rev() {
        if let (Some(gone), Some(whole), Some((name, _))) =
            (dropped.get(index), whole.get(index), LOGS.get(index))
            && *gone > 0
        {
            omitted.push(format!("{gone} of {whole} {name}"));
        }
    }
    (page, text, omitted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_page_keeps_its_locators() {
        let entry = json!({ "level": "log", "text": "x".repeat(600), "timestamp": "t" });
        let page = json!({
            "url": "http://localhost/", "title": "A", "loading": false,
            "visibleText": "word ".repeat(4000),
            "accessibilityTree": "- button [ref=vanish-1-e1]\n".repeat(400),
            "consoleEntries": vec![entry; 60], "networkEntries": [], "actionTimeline": [],
            "screenshot": { "mimeType": "image/png", "width": 1, "height": 1 },
        });
        let (page, text, omitted) = bounded(page);
        assert!(text.len() <= MAX_SNAPSHOT_BYTES, "{}", text.len());
        assert_eq!(page["consoleEntries"].as_array().unwrap().len(), 1);
        assert!(units(page["accessibilityTree"].as_str().unwrap()) > 8_000);
        assert_eq!(
            omitted,
            [
                "20 older console entries",
                "console entries text after 500 characters",
                "visibleText after 4000 characters (use preview_evaluate for more)",
                "39 of 40 consoleEntries",
            ]
        );
        let small = json!({
            "url": "u", "title": "t", "loading": false, "visibleText": "v",
            "accessibilityTree": "- a", "consoleEntries": [], "networkEntries": [],
            "actionTimeline": [], "screenshot": {},
        });
        assert!(bounded(small).2.is_empty());
    }

    #[test]
    fn a_site_is_named_in_a_file_name() {
        for (url, slug) in [
            ("https://www.Example.com:80/a?b", "www-example-com"),
            ("http://[::1]:3000/", "1"),
            ("data:text/html,x", "site"),
            ("nonsense", "site"),
        ] {
            assert_eq!(site_slug(url), slug);
        }
    }

    #[test]
    fn failures_say_what_to_do() {
        let context = |tab: Option<&str>| Context {
            kind: PreviewAutomationOperation::Click,
            tab: tab.map(str::to_owned),
            timeout: Duration::from_secs(15),
            selector: Some(("locator", 9)),
        };
        let gone = context(None).failure(&OperationError::NoTab("x".to_owned()));
        assert_eq!(
            gone.0["message"],
            "No active preview tab was found for click. Call preview_open first."
        );
        let late = context(Some("tab_1")).failure(&OperationError::Timeout {
            message: "late".to_owned(),
            timeout_ms: Some(200),
            reason: Some("Why.".to_owned()),
            stages: None,
        });
        assert_eq!(
            late.0["message"],
            "Preview automation click timed out after 200ms. Why."
        );
        assert_eq!(late.0["tabId"], "tab_1");
        let wrong = context(None).failure(&OperationError::Selector {
            message: "Unknown engine".to_owned(),
            stale: false,
        });
        assert_eq!(wrong.0["cause"], "Unknown engine");
        assert!(
            wrong.0["message"]
                .as_str()
                .unwrap()
                .contains("an invalid locator (9 characters)")
        );
    }

    #[test]
    fn only_a_press_takes_modifiers() {
        let refused = operation(
            "preview_act",
            json!({ "action": "click", "x": 1, "y": 2, "modifiers": ["Shift"] }),
        );
        assert_eq!(
            refused.err().unwrap().0["message"],
            "click does not take modifiers; only press does."
        );
        let press = operation(
            "preview_act",
            json!({ "action": "press", "key": "a", "modifiers": ["Shift"], "timeoutMs": 200 }),
        );
        let (common, operation) = press.ok().unwrap();
        assert_eq!(common.timeout, Duration::from_millis(200));
        assert!(matches!(operation, Operation::Press(_)));
    }
}
