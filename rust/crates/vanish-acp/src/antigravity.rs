//! What is specific to Google's `agy acp`.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::ask::{ApprovalOption, Decision, Question, QuestionOption};
use crate::error::Error;
use crate::policy::{ApprovalPolicy, ChangedPaths, Disposition, RuntimeMode, RuntimePolicy};
use crate::process::Launch;

/// Environment variables that would make `agy` use a key or project the user did not choose
/// here, or move its files.
const REMOVED_ENV: [&str; 15] = [
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT",
    "GOOGLE_GENAI_USE_VERTEXAI",
    "GCLOUD_PROJECT",
    "CLOUDSDK_CORE_PROJECT",
    "AGY_ACP_CCPA_PROJECT",
    "AGY_ACP_ENABLE_OAUTH",
    "GEMINI_HOME",
    "BROWSER",
    "ELECTRON_RUN_AS_NODE",
    "CHROME_CRASHPAD_PIPE_NAME",
];

/// A key the user typed in for this app. `Debug` does not print it.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// # Errors
    ///
    /// When the key is blank.
    pub fn new(key: &str) -> Result<Self, Error> {
        match key.trim() {
            "" => Err(Error::Invalid("Enter an API key.".into())),
            key => Ok(Self(key.to_owned())),
        }
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

/// How `agy` signs in for one profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SignIn {
    /// A Google account, through `agy`'s own sign-in ([`crate::Login`]).
    #[default]
    Google,
    /// A Gemini API key.
    GeminiApiKey(ApiKey),
    /// Agent Platform (Vertex AI) with an express mode key.
    AgentPlatformKey(ApiKey),
    /// Agent Platform in a Google Cloud project.
    AgentPlatformProject {
        project: String,
        location: String,
        api_key: Option<ApiKey>,
    },
}

impl SignIn {
    /// The ACP authentication method.
    fn method(&self) -> &'static str {
        match self {
            Self::Google => "oauth-personal",
            Self::GeminiApiKey(_) => "gemini-api-key",
            Self::AgentPlatformKey(_) | Self::AgentPlatformProject { .. } => "agent-platform",
        }
    }

    /// The variable `agy` reads the key from.
    fn key(&self) -> Option<(&'static str, &ApiKey)> {
        match self {
            Self::GeminiApiKey(key) => Some(("GEMINI_API_KEY", key)),
            Self::AgentPlatformKey(key)
            | Self::AgentPlatformProject {
                api_key: Some(key), ..
            } => Some(("GOOGLE_API_KEY", key)),
            Self::Google | Self::AgentPlatformProject { api_key: None, .. } => None,
        }
    }

    /// `agy`'s settings file for a profile. It never holds a key. The project goes here because
    /// `GOOGLE_API_KEY` would take precedence over one in the environment.
    fn settings(&self) -> Value {
        let mut settings = json!({"auth": {"type": self.method()}});
        if let Self::AgentPlatformProject {
            project, location, ..
        } = self
        {
            settings["gcp"] = json!({"project": project, "location": location});
        }
        settings
    }
}

/// `agy`'s data directory below a profile.
const DATA_DIR: &str = "antigravity-acp";
const USED: &str = "signed-in-here";

const TEXT_LIMIT: usize = 8_000;
const LABEL_LIMIT: usize = 512;

/// One account: a folder that belongs to `agy`. The user picks which one to start. This crate
/// creates the folder, writes the sign-in choice to `agy`'s settings file, and reads nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    directory: PathBuf,
    sign_in: SignIn,
}

impl Profile {
    /// Selects the folder of `account` below `root`, creating it if it is new.
    ///
    /// # Errors
    ///
    /// When `root` is not absolute, `account` is empty or longer than 64 bytes, a Google Cloud
    /// project or location is blank, or the folder cannot be written.
    pub fn create(root: &Path, account: &str, sign_in: SignIn) -> Result<Self, Error> {
        if let SignIn::AgentPlatformProject {
            project, location, ..
        } = &sign_in
            && (project.trim().is_empty() || location.trim().is_empty())
        {
            return Err(Error::Invalid(
                "Agent Platform needs a Google Cloud project and location.".into(),
            ));
        }
        if !root.is_absolute() || account.is_empty() || account.len() > 64 {
            return Err(Error::Invalid(
                "An Antigravity profile needs an absolute folder and an account id of 1 to 64 bytes."
                    .into(),
            ));
        }
        let directory = Self::folder(root, account);
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(directory.join(DATA_DIR))?;
        std::fs::write(
            directory.join(DATA_DIR).join("settings.json"),
            format!("{}\n", sign_in.settings()),
        )?;
        Ok(Self { directory, sign_in })
    }

    fn folder(root: &Path, account: &str) -> PathBuf {
        // Hex keeps ids apart on file systems that ignore case.
        let mut name = String::with_capacity(account.len() * 2);
        for byte in account.bytes() {
            // Writing to a String cannot fail.
            let _ = write!(name, "{byte:02x}");
        }
        root.join(name)
    }

    /// Whether somebody signed in to the folder of `account`: that was noted, or, from before it
    /// was, there is a chat.
    #[must_use]
    pub fn is_used(root: &Path, account: &str) -> bool {
        let folder = Self::folder(root, account);
        let chats = std::fs::read_dir(folder.join(DATA_DIR).join("conversations"));
        folder.join(USED).exists() || chats.is_ok_and(|mut chats| chats.next().is_some())
    }

    /// Notes that somebody signed in to this folder. `agy` does not say where it keeps that, and
    /// it is not for this app to read.
    ///
    /// # Errors
    ///
    /// When the folder cannot be written.
    pub fn mark_used(&self) -> Result<(), Error> {
        Ok(std::fs::write(self.directory.join(USED), "")?)
    }

    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }
}

/// Whose files `agy` works with.
#[derive(Debug, Clone, Copy)]
pub enum Home<'a> {
    /// An account of this app, with everything in the account's folder.
    Profile(&'a Profile),
    /// The folder of the user's own `agy`, as a second terminal would use it. `agy` finds its
    /// sign-in there by itself.
    Shared {
        /// Usually `~/.gemini`.
        gemini_dir: &'a Path,
        /// The name of the folder below it that holds the conversations. A conversation can
        /// only be continued with the one it is in.
        app_data_dir: &'a str,
    },
}

impl Home<'_> {
    /// Where `agy` in a terminal keeps its conversations.
    pub const USER_DATA_DIR: &'static str = "antigravity-cli";
}

/// How to start `agy acp`.
#[must_use]
pub fn launch(
    executable: impl Into<PathBuf>,
    base_env: impl IntoIterator<Item = (OsString, OsString)>,
    home: Home<'_>,
) -> Launch {
    let mut env: BTreeMap<OsString, OsString> = base_env
        .into_iter()
        .filter(|(name, _)| {
            let name = name.to_string_lossy();
            !REMOVED_ENV
                .iter()
                .any(|removed| removed.eq_ignore_ascii_case(&name))
        })
        .collect();
    env.insert("AGY_CLI_DISABLE_AUTO_UPDATE".into(), "true".into());
    let (gemini_dir, app_data_dir, sign_in) = match home {
        Home::Profile(profile) => {
            // Without these, agy keeps one sign-in in the OS keyring for every profile.
            env.insert("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into());
            env.insert("AGY_ACP_FORCE_FILE_STORAGE".into(), "1".into());
            let sign_in = Some(&profile.sign_in);
            (profile.directory.as_path(), DATA_DIR, sign_in)
        }
        Home::Shared {
            gemini_dir,
            app_data_dir,
        } => (gemini_dir, app_data_dir, None),
    };
    env.insert("GEMINI_HOME".into(), gemini_dir.into());
    let args = vec![
        "acp".into(),
        "--gemini-dir".into(),
        gemini_dir.into(),
        "--app-data-dir".into(),
        app_data_dir.into(),
    ];
    if let Some((name, key)) = sign_in.and_then(SignIn::key) {
        env.insert(name.into(), key.0.clone().into());
    }
    Launch {
        program: executable.into(),
        args,
        env,
        cwd: None,
        auth_method: sign_in
            .filter(|sign_in| **sign_in != SignIn::Google)
            .map(SignIn::method),
        own_files: Some(gemini_dir.join(app_data_dir).join("brain")),
        gates: None,
    }
}

/// The names of the MCP servers `agy` itself starts for `launch`, from the settings of its
/// folder. Empty when there are none or they cannot be read.
#[must_use]
pub fn configured_mcp_servers(launch: &Launch) -> HashSet<String> {
    let Some(home) = launch.env.get(OsStr::new("GEMINI_HOME")) else {
        return HashSet::new();
    };
    let path = Path::new(home).join("config").join("mcp_config.json");
    let config: Value = std::fs::read(path)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default();
    let servers = config["mcpServers"].as_object().into_iter().flatten();
    servers
        .filter(|(_, server)| server["disabled"] != true)
        .map(|(name, _)| name.clone())
        .collect()
}

/// Older releases keep one Google sign-in for every profile of the computer, so two accounts
/// would overwrite each other.
pub const MINIMUM_VERSION: [u32; 3] = [1, 5, 30];

/// The release in a version string such as `agy_acp_server_1.5.30`.
#[must_use]
pub fn parse_version(version: &str) -> Option<[u32; 3]> {
    let rest = version
        .strip_prefix("agy_acp_server_")
        .or_else(|| version.strip_prefix('v'))
        .unwrap_or(version);
    let mut parts = rest.splitn(3, '.');
    let major = parts.next()?;
    let minor = parts.next()?;
    let patch = parts.next()?;
    let patch = &patch[..patch
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(patch.len())];
    let number = |text: &str| {
        text.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| text.parse().ok())
            .flatten()
    };
    Some([number(major)?, number(minor)?, number(patch)?])
}

/// The `_meta` of `session/new` and its relatives.
pub(crate) fn session_meta(
    initialized: &Value,
    system_prompt_append: Option<&str>,
    eager_mcp_servers: &[String],
) -> Option<Value> {
    let mut antigravity = Map::new();
    let appends =
        initialized["agentCapabilities"]["_meta"]["antigravity"]["systemPrompt"]["append"] == true;
    if let Some(append) = system_prompt_append
        && appends
    {
        antigravity.insert("systemPrompt".into(), json!({"append": append}));
    }
    // agy 1.5.26 loads client MCP servers lazily unless `_meta` names them eager.
    let version = initialized["agentInfo"]["version"]
        .as_str()
        .and_then(parse_version);
    if !eager_mcp_servers.is_empty() && version.is_some_and(|version| version >= [1, 5, 26]) {
        antigravity.insert("eagerMcpServers".into(), json!(eager_mcp_servers));
    }
    (!antigravity.is_empty()).then(|| json!({"antigravity": antigravity}))
}

/// The session modes that match a runtime mode, the best first: `agy` gave them other names over
/// time. None allows more than the runtime mode.
#[must_use]
pub fn session_modes(mode: RuntimeMode) -> &'static [&'static str] {
    match mode {
        // Without `yolo` the agent still asks for commands, and the policy allows them.
        RuntimeMode::FullAccess => &["yolo", "accept-edits", "auto_edit"],
        RuntimeMode::AutoAcceptEdits => &["accept-edits", "auto_edit"],
        RuntimeMode::Auto => &["auto"],
        RuntimeMode::ApprovalRequired => &[ASKS_FIRST],
    }
}

/// The session mode that asks before every edit and command.
pub(crate) const ASKS_FIRST: &str = "default";

/// The app's own MCP server. Its tools check their caller, so Auto and Auto-accept edits run
/// them without asking.
#[derive(Debug, Clone, Default)]
pub struct OwnMcpTools {
    pub server: String,
    pub tools: HashSet<String>,
}

impl OwnMcpTools {
    fn has(&self, tool: &str, arguments: Option<&Value>) -> bool {
        const SEARCH: &str = "tool_search";
        const CALL: &str = "tool_call";
        if self.tools.contains(tool) || tool == SEARCH {
            return true;
        }
        let target = arguments
            .and_then(|arguments| arguments["name"].as_str())
            .map_or("", str::trim);
        tool == CALL && target != CALL && target != SEARCH && self.tools.contains(target)
    }

    fn requested_by(&self, tool_call: &Value) -> bool {
        let title = tool_call["title"].as_str().map_or("", str::trim);
        let title = title.strip_suffix('?').unwrap_or(title);
        let word = |name: &&str| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        };
        let input = &tool_call["rawInput"];
        // `call_mcp_tool` is the one call whose input names a server and a tool.
        if let Some(tool) = title.strip_prefix("MCP Tool ").filter(word) {
            return input["ServerName"] == self.server.as_str()
                && input["ToolName"] == tool
                && self.has(tool, input.get("Arguments"));
        }
        if input["CommandLine"].is_string() {
            return false;
        }
        title
            .strip_prefix("Run mcp_")
            .and_then(|rest| rest.strip_prefix(self.server.as_str()))
            .and_then(|rest| rest.strip_prefix('_'))
            .filter(word)
            .is_some_and(|tool| self.has(tool, Some(input)))
    }
}

/// The policy's answer, adjusted for how `agy` asks.
#[must_use]
pub fn permission_disposition(
    policy: &RuntimePolicy,
    base: Disposition,
    tool_call: &Value,
    own: Option<&OwnMcpTools>,
) -> Disposition {
    if base == Disposition::Deny {
        return Disposition::Deny;
    }
    if matches!(
        policy.runtime_mode,
        RuntimeMode::Auto | RuntimeMode::AutoAcceptEdits
    ) && matches!(policy.approval_policy, None | Some(ApprovalPolicy::Never))
        && own.is_some_and(|own| own.requested_by(tool_call))
    {
        return Disposition::Allow;
    }
    // agy's Auto already reviewed what it sends, so the user decides the rest.
    if policy.runtime_mode == RuntimeMode::Auto {
        return Disposition::Ask;
    }
    base
}

/// Whether a call changes nothing but what belongs to the conversation: `agy` writes its plans or
/// looks after its own background tasks. It asks for these too when it has to ask first, because
/// that goes by the names of tools.
#[must_use]
pub fn is_housekeeping(
    policy: &RuntimePolicy,
    kind: &str,
    changed: &ChangedPaths,
    tool_call: &Value,
) -> bool {
    let own_file = matches!(kind, "edit" | "delete" | "move") && policy.keeps_to_own_files(changed);
    let own_task = tool_call["name"] == "manage_task"
        && matches!(
            tool_call["rawInput"]["Action"].as_str(),
            Some("list" | "status" | "kill")
        );
    own_file || own_task
}

/// Native questions share the permission method, but their choices are not approvals.
pub(crate) fn is_question(tool_call: &Value) -> bool {
    tool_call["toolCallId"]
        .as_str()
        .is_some_and(|id| id.starts_with("interaction_"))
}

fn bounded_label(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some(_) => {
            let head: String = text.chars().take(limit - 3).collect();
            format!("{head}...")
        }
        None => text.to_owned(),
    }
}

fn option_label(option: &Value) -> String {
    let name = option["name"].as_str().map_or("", str::trim);
    let id = option["optionId"].as_str().unwrap_or_default();
    bounded_label(if name.is_empty() { id } else { name }, LABEL_LIMIT)
}

/// The question behind an `interaction_` permission request.
#[must_use]
pub fn question(params: &Value) -> Option<Question> {
    let tool_call = &params["toolCall"];
    let options = params["options"].as_array()?;
    if !is_question(tool_call) || options.is_empty() {
        return None;
    }
    let mut ids = HashSet::new();
    for option in options {
        let id = option["optionId"].as_str()?;
        if id.trim().is_empty() || !ids.insert(id) {
            return None;
        }
    }
    let title = tool_call["title"].as_str().map_or("", str::trim);
    Some(Question {
        id: tool_call["toolCallId"].as_str()?.to_owned(),
        header: "Question".into(),
        question: bounded_label(
            if title.is_empty() {
                "Choose an option."
            } else {
                title
            },
            TEXT_LIMIT,
        ),
        options: options
            .iter()
            .map(|option| QuestionOption {
                label: option_label(option),
                description: option_label(option),
                value: option["optionId"].as_str().map(str::to_owned),
            })
            .collect(),
        multi_select: false,
        allow_custom_answer: Some(false),
        required: None,
        min_selections: None,
    })
}

/// The option the user's answer to [`question`] names, by id or else by an unambiguous label.
#[must_use]
pub fn answered_option(params: &Value, answer: &Value) -> Option<String> {
    let answer = match answer {
        Value::Array(items) if items.len() == 1 => items[0].as_str()?,
        other => other.as_str()?,
    };
    let options = params["options"].as_array()?;
    let chosen = options
        .iter()
        .find(|option| option["optionId"] == answer)
        .or_else(|| {
            let mut labelled = options
                .iter()
                .filter(|option| option_label(option) == answer);
            labelled.next().filter(|_| labelled.next().is_none())
        })?;
    chosen["optionId"].as_str().map(str::to_owned)
}

/// The id of the first option of `kind`.
#[must_use]
pub fn option_of_kind<'a>(params: &'a Value, kind: &str) -> Option<&'a Value> {
    params["options"].as_array()?.iter().find(|option| {
        option["kind"] == kind
            && option["optionId"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty())
    })
}

/// The buttons of an approval card.
#[must_use]
pub fn approval_options(params: &Value) -> Vec<ApprovalOption> {
    let button = |decision, label: &str, warning| ApprovalOption {
        decision,
        label: label.into(),
        warning,
    };
    let mut options = Vec::new();
    if option_of_kind(params, "allow_once").is_some() {
        options.push(button(Decision::Accept, "Allow once", None));
    }
    if let Some(always) = option_of_kind(params, "allow_always") {
        let meta = &always["_meta"]["agy.security.warning"];
        let warning = ["message", "title"]
            .iter()
            .filter_map(|key| meta[*key].as_str())
            .map(str::trim)
            .find(|text| !text.is_empty())
            .map(|text| bounded_label(text, LABEL_LIMIT));
        options.push(button(
            Decision::AcceptForSession,
            "Allow for this thread",
            warning,
        ));
    }
    if option_of_kind(params, "reject_once").is_some() {
        options.push(button(Decision::Decline, "Deny", None));
    }
    options.push(button(Decision::Cancel, "Cancel", None));
    options
}

/// One step of an agent's to-do list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TodoStep {
    pub text: String,
    pub status: StepStatus,
}

/// Progress of a [`TodoStep`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Running,
    Completed,
}

/// `agy` reports its checklist only as `update_steps` tool calls, never as ACP plans.
#[derive(Debug, Default)]
pub struct UpdateSteps(HashSet<String>);

#[derive(Debug)]
pub enum Steps {
    /// Not an `update_steps` call.
    Other,
    /// Part of one, with nothing new to show.
    Silent,
    List(Vec<TodoStep>),
}

impl UpdateSteps {
    pub fn read(&mut self, update: &Value) -> Steps {
        let Some(id) = update["toolCallId"].as_str() else {
            return Steps::Other;
        };
        let kind = update["kind"].as_str();
        if update["title"] == "Run update_steps" && matches!(kind, None | Some("other")) {
            self.0.insert(id.to_owned());
        }
        if !self.0.contains(id) {
            return Steps::Other;
        }
        if matches!(update["status"].as_str(), Some("completed" | "failed")) {
            self.0.remove(id);
        }
        let Some(steps) = update["rawInput"]["steps"].as_array() else {
            return Steps::Silent;
        };
        Steps::List(
            steps
                .iter()
                .filter_map(|step| {
                    Some(TodoStep {
                        text: step["title"].as_str()?.to_owned(),
                        status: match step["status"].as_str() {
                            Some("done" | "completed") => StepStatus::Completed,
                            Some("in_progress" | "inProgress") => StepStatus::Running,
                            _ => StepStatus::Pending,
                        },
                    })
                })
                .enumerate()
                .map(|(index, mut step)| {
                    step.text = match step.text.trim() {
                        "" => format!("Step {}", index + 1),
                        text => text.to_owned(),
                    };
                    step
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plans_and_own_tasks_are_housekeeping() {
        let folder = tempfile::tempdir().unwrap();
        let brain = folder.path().join("brain");
        let policy = RuntimePolicy {
            cwd: Some(folder.path().join("work")),
            own_files: Some(brain.clone()),
            ..RuntimePolicy::default()
        };
        let edits = |paths: &[&Path]| {
            let paths = paths.iter().map(|path| path.to_string_lossy().into_owned());
            is_housekeeping(
                &policy,
                "edit",
                &ChangedPaths::Known(paths.collect()),
                &json!({"name": "write_file"}),
            )
        };
        let plan = brain.join("s1").join("plan.md");
        assert!(edits(&[&plan]));
        assert!(!edits(&[&plan, &folder.path().join("work/a.txt")]));
        assert!(!edits(&[&brain.join("..").join("settings.json")]));
        assert!(!edits(&[]));

        let task = |action: &str| {
            let call = json!({"name": "manage_task", "rawInput": {"Action": action}});
            is_housekeeping(&policy, "other", &ChangedPaths::default(), &call)
        };
        assert!(task("list") && task("status") && task("kill"));
        assert!(!task("send_input") && !task(""));
    }
}
