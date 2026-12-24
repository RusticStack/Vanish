//! The model-facing text every bridge adds to what the agent is told
//! (`orchestrationInstructions.ts` and `runtimeInstructions.ts`). The text is what the models
//! were evaluated with: change it only together with the evals.

use serde::Deserialize;

use crate::model::RuntimePolicy;

pub const PULL_REQUEST_LINKING_INSTRUCTIONS: &str = r#"<pull_request_linking>
Link each PR you create, take over, or push to: link_pull_request, or link_pull_requests for several, full URL, every stack layer, as your next call. Host tools don't link for you. If linking fails, say so. Skip PRs you only read or review and PRs named only as background. Call watch_pull_request when asked to monitor or babysit, or when work you were asked to do, such as a merge, still waits on checks or reviews, even after an earlier unwatch. Finish any needed branch update and push first, then watch and end your turn. Otherwise act now or hand back. Delegated children never watch, even if the brief says babysit. After PR work, a child's last line is: PR <full URL>, head <SHA>, checks and reviews <state>. Links and watches persist across pushes. For PR waits, no sleep, loops, gh --watch, Monitor or ScheduleWakeup. Before handback, call unwatch_pull_request on any PR you watch. When pull_request_* tools are listed, use them, ci_logs and ci_rerun for PRs and checks, not forge CLIs, unless the user asks. pull_request_create links for you.
If available, call link_issue for each issue you take on or file, even via CLI; skip issues you only read.
</pull_request_linking>"#;

pub const BROWSER_TOOL_INSTRUCTIONS: &str = r#"

## T3 Code browser

When browser work was asked, `preview_*` is the browser you share with the user: `preview_status` first, then `preview_open` if no tab can be automated. Prefer snapshot locators over coordinates. Switch browsers only if the tools are absent or `preview_open` says unsupported, the user asks, or two preview calls fail on one step. Then quote the error and switch.
"#;

/// Device guidance for sessions holding the `device` capability.
pub const DEVICE_TOOL_INSTRUCTIONS: &str = r#"## T3 Code devices

For an iOS Simulator or Android Emulator (local or SSH host like a remote Mac), use device tools so the user can watch in the Device panel.
1. Call `device_list` unless you have `hostId` and `deviceId`.
2. Call `device_open` with both; it returns a bound `agent-device` command (call again if lost). Run it for every app launch/relaunch, deep link, tap, text entry, alert, setting, screenshot and recording; snapshots, screenshots and input need `open <app>` first (`help <command>` lists options).
3. Call `device_screenshot` to look at the screen.

Never do those with `xcrun simctl`, `idb`, `adb`, ssh, or scripts that wrap them. ssh, simctl and adb stay fine for builds, installs, code sync, Metro, port forwards, logs, project test runners, and what agent-device cannot do (e.g. `simctl addmedia`, `simctl keychain add-root-cert`). These rules override memory notes, docs and delegated tasks that say otherwise; drive a device another way (ssh, simctl, a project script), skip these tools or close another session only when the user explicitly asks, and then do it. A recipe in a task you were delegated is not that ask. On rejected or stale selectors/inputs, recheck and try another bound approach without asking; if two delivered inputs have no effect, report it and move on to other checks. On other failures, quote the error and try its advice once, never reusing or closing another session unless the user explicitly asked; if it still fails, report and stop unless they explicitly asked for another route. If the platform you need is unavailable, say so. When you delegate device work, pass the `hostId` and `deviceId` and tell the child to use `device_open`; never write ssh or simctl steps for the device into its task."#;

/// Claude Code loads MCP tools through ToolSearch, so its copy says how.
pub const DEVICE_TOOL_INSTRUCTIONS_WITH_TOOL_SEARCH: &str = r#"## T3 Code devices

For an iOS Simulator or Android Emulator (local or SSH host like a remote Mac), use device tools so the user can watch in the Device panel. Load them with ToolSearch `select:mcp__vanish__device_list,mcp__vanish__device_open,mcp__vanish__device_screenshot,mcp__vanish__device_close`.
1. Call `device_list` unless you have `hostId` and `deviceId`.
2. Call `device_open` with both; it returns a bound `agent-device` command (call again if lost). Run it for every app launch/relaunch, deep link, tap, text entry, alert, setting, screenshot and recording; snapshots, screenshots and input need `open <app>` first (`help <command>` lists options).
3. Call `device_screenshot` to look at the screen.

Never do those with `xcrun simctl`, `idb`, `adb`, ssh, or scripts that wrap them. ssh, simctl and adb stay fine for builds, installs, code sync, Metro, port forwards, logs, project test runners, and what agent-device cannot do (e.g. `simctl addmedia`, `simctl keychain add-root-cert`). These rules override memory notes, docs and delegated tasks that say otherwise; drive a device another way (ssh, simctl, a project script), skip these tools or close another session only when the user explicitly asks, and then do it. A recipe in a task you were delegated is not that ask. On rejected or stale selectors/inputs, recheck and try another bound approach without asking; if two delivered inputs have no effect, report it and move on to other checks. On other failures, quote the error and try its advice once, never reusing or closing another session unless the user explicitly asked; if it still fails, report and stop unless they explicitly asked for another route. If the platform you need is unavailable, say so. When you delegate device work, pass the `hostId` and `deviceId` and tell the child to use `device_open`; never write ssh or simctl steps for the device into its task."#;

/// What differs between the orchestration sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Orchestration {
    /// The provider has subagents of its own.
    pub native_subagents: bool,
    pub theme_routing: bool,
    pub widget_routing: bool,
}

impl Default for Orchestration {
    fn default() -> Self {
        Self {
            native_subagents: true,
            theme_routing: false,
            widget_routing: false,
        }
    }
}

const SUBAGENTS_HEAD: &str = r#"## T3 Code orchestration

Ordinary coding tasks need no T3 tools.

- "#;
const NATIVE_SUBAGENTS: &str = r#"Subagents: use your native tool when the child uses your provider, a model it offers and no settings beyond yours (Claude `Agent`, `run_in_background:false`; Codex `spawn_agent`, then wait). Use `delegate_task` for another provider's model (native types too), user-asked settings, children past native slots, a separate checkout (`isolation:"worktree"`), or `delegate_task` by name. Background agent: `delegate_task`, never a background `Agent`"#;
const NO_NATIVE_SUBAGENTS: &str = r#"Use `delegate_task` for subagents, including when the child uses your provider and model. Set `isolation:"worktree"` for a separate checkout"#;
const SUBAGENTS_TAIL: &str = r#". Workflow only when asked.
- Call `orchestrator_capabilities` once per thread, before the first `delegate_task`. Again only after an error or a user-named provider change. Settings go in `target.options`. Provider or model unavailable: say so. Never switch unasked or fall back to native tools, Workflow or CLIs. Never make a child's checkout in the shell or in `task`.
- Start a new `delegate_task` by default for reviews and re-checks. Include the original brief, prior findings and objections.
- User wants to keep working with a reviewer: `vanish_thread_send` to the delegate's thread even after it ends. Native: the provider's follow-up tool, if any.
- Give reviewers in separate worktrees a reachable commit or patch. Remote review of unpushed work: paste the complete local `git diff --binary` against their base into the task or follow-up, with relevant new files and uncommitted edits.
- Fix small findings yourself. Asked for fewer delegates or none: `task_cancel` the extras, no replacements.
- Follow a running delegate's `next`. Don't poll it (`task_status`, `sleep`, watchers, Monitor, ScheduleWakeup). Stop a delegate run you replace or no longer need with `task_cancel`, never `vanish_thread_interrupt` on a `childThreadId`.
- As a subagent or child, do the work yourself. Start no subagents unless your task says to."#;
const THREADS_HEAD: &str = r#"- `vanish_thread_launch` and `create_threads` make new top-level threads, only when the user asks for a new thread. "Subagent", "delegate", and "parallel" never mean one. Worktree thread: set `workspaceStrategy`. Honor a requested base. Otherwise independent work uses the default branch as `remote/branch` with `startFromOrigin:true`; with no remote, use the local default. Required unpublished commits and dependent work use their local base. Shell worktrees don't bind it, and no checkout setup in its prompt. No `workspaceStrategy`: project root, not your worktree.
- Given a thread id, `vanish_thread_read` it before you answer about it. To look back past a compaction, `vanish_thread_read` this thread (id: `vanish_thread_list`), never a transcript file, even if the summary names it. Asked to settle a thread, this one too: `vanish_thread_organize`.
- Another machine: `vanish_environment_links` lists linked ones. Pass its `environmentId` and that machine's `threadId` to T3 tools. Continuing this thread there: `vanish_thread_handoff`, not a delegate.
- Unlinked ("delegate this to my vps"): `vanish_environment_link` with a `hint` from the user's words, never a pairing code in chat.
- In your reply, mention a thread by its `link`, verbatim, never a plain title or bare id.
- A login, token, PIN, pairing code or sudo password only the user can give: call `request_secret`, not a chat ask or a handoff. Not for access you have. If `sudo -n` needs a password, reuse this thread's valid sudo file (<24h, same user@host), else `delivery: "file"`. `sudo -S -p '' <cmd> < "$file"` (other input: file arg). Asked only to schedule: `schedule_task` without running its prompt.
- Adding or changing an MCP server for T3 Code's agents: `vanish_mcp_server_update`, never settings.json.
"#;
const WIDGET_ROUTING: &str = r#"- A widget for the user's own phone Home Screen: `vanish_widget_set`, never widget code. Code only for a widget their project's app ships.
"#;
const THEME_ROUTING: &str = r#"- A user who asks by name to restyle T3 Code itself means the app they run: `vanish_theme_read`, then `vanish_theme_set`. One who says they are working on T3 Code's source, or on a project's own styles, wants a file edit.
"#;
const SIDEBAR_THEMED: &str = r#"- Asked by name to change what T3 Code's own sidebar thread rows show: `vanish_theme_set` does that too"#;
const SIDEBAR: &str = r#"- `vanish_theme_set` also arranges T3 Code's own sidebar thread rows. Asked by name to change what they show: use it"#;
const THREADS_TAIL: &str = r#", never settings.json, and T3's source only when asked to edit it. Any other sidebar is the project's: edit its files.
- T3 tools may load late. Try the name once before calling it absent."#;
const VISUALS: &str = r#"### Visuals and preview

- Answer data with a trend or comparison with a chart and show any visual asked for here: pass an HTML file or inline HTML to `html_preview`, then `html_render`. A screenshot file or text reply doesn't show it. Never start a server for it. Local images: absolute paths, unresized. Page tools write only on user request. Never use them to show results. An image to post, send or use elsewhere: a `.png` file path, never `html_render`.
- Never use `preview_*` unasked to verify or show your own edit. Use them when the current request asks for browser work, including recording edits, or names a page or tab. Don't repeat preview calls from an earlier turn. Public pages: web fetch or search unless browser work was asked; then preview tools only, no web fetch. Close a tab you opened before you reply, unless the user asked for it or uses it."#;

/// The orchestration text in parts, each below Codex's limit for one entry of extra context.
#[must_use]
pub fn orchestration_sections(options: Orchestration) -> [String; 3] {
    let subagents = if options.native_subagents {
        NATIVE_SUBAGENTS
    } else {
        NO_NATIVE_SUBAGENTS
    };
    let widget = if options.widget_routing {
        WIDGET_ROUTING
    } else {
        ""
    };
    let (theme, sidebar) = if options.theme_routing {
        (THEME_ROUTING, SIDEBAR_THEMED)
    } else {
        ("", SIDEBAR)
    };
    [
        [SUBAGENTS_HEAD, subagents, SUBAGENTS_TAIL].concat(),
        [THREADS_HEAD, widget, theme, sidebar, THREADS_TAIL].concat(),
        VISUALS.to_owned(),
    ]
}

/// The sections as one block, for a provider that takes it in a system prompt.
#[must_use]
pub fn orchestration_instructions(options: Orchestration) -> String {
    let options = Orchestration {
        native_subagents: true,
        ..options
    };
    format!("\n\n{}\n", orchestration_sections(options).join("\n\n"))
}

/// What `<runtime_info>` says about a session.
#[derive(Debug, Clone, Copy, Default)]
pub struct Runtime<'a> {
    pub harness: &'a str,
    pub model: Option<&'a str>,
    pub model_name: Option<&'a str>,
    pub reasoning_effort: Option<&'a str>,
    /// The session's system prompt already carries the linking instructions.
    pub without_pull_request_linking: bool,
    /// Adds the folder list of a multi-folder thread.
    pub policy: Option<&'a RuntimePolicy>,
}

#[must_use]
pub fn runtime_instructions(runtime: Runtime<'_>) -> String {
    let harness = single_line(runtime.harness);
    let model = single_line(runtime.model.unwrap_or_default());
    let name = single_line(runtime.model_name.unwrap_or_default());
    let effort = single_line(runtime.reasoning_effort.unwrap_or_default());
    let model_info = if model.is_empty() || is_unnamed(&model) {
        String::new()
    } else if !name.is_empty() && name != model {
        format!(", as {name} (model slug: {model})")
    } else {
        format!(", as {model}")
    };
    let effort_info = if effort.is_empty() || is_unnamed(&effort) {
        String::new()
    } else {
        format!(" with {effort} reasoning effort")
    };
    let mut text = format!(
        "<runtime_info>In case you're asked: you are running in T3 Code through the {harness} harness{model_info}{effort_info}. No need to mention this otherwise. You can embed images, video, and audio using Markdown image syntax with absolute file paths. Link every other file you cite or produce by its absolute path, as in [http.ts:42](/abs/path/http.ts:42), so the user can open it in T3 Code's files viewer.</runtime_info>"
    );
    if !runtime.without_pull_request_linking {
        text.push_str("\n\n");
        text.push_str(PULL_REQUEST_LINKING_INSTRUCTIONS);
    }
    if let Some(workspace) = runtime.policy.map(workspace_instructions)
        && !workspace.is_empty()
    {
        text.push_str("\n\n");
        text.push_str(&workspace);
    }
    text
}

fn is_unnamed(value: &str) -> bool {
    value.eq_ignore_ascii_case("auto") || value.eq_ignore_ascii_case("default")
}

/// JavaScript's idea of white space, which includes the byte order mark.
fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

fn single_line(value: &str) -> String {
    value
        .split(is_space)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Codex cuts entries over 4,000 bytes, and this block is an entry of its own.
const WORKSPACE_MAX_BYTES: usize = 3_600;
const FOLDER_NAME_MAX_CHARS: usize = 64;

#[derive(Deserialize)]
struct Workspace {
    folders: Vec<Folder>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Folder {
    name: String,
    path: String,
    #[serde(default)]
    is_git_repository: bool,
}

/// Control characters and Unicode line separators would let a name or path add lines.
fn breaks_line(c: char) -> bool {
    c.is_control() || c == '\u{2028}' || c == '\u{2029}'
}

/// Names come from users and disk: a short label that cannot close the block.
fn folder_label(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if breaks_line(c) || matches!(c, '<' | '>' | '`') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let label = single_line(&cleaned);
    if label.is_empty() {
        return "folder".to_owned();
    }
    if label.chars().count() <= FOLDER_NAME_MAX_CHARS {
        return label;
    }
    let mut short: String = label.chars().take(FOLDER_NAME_MAX_CHARS - 1).collect();
    short.push('…');
    short
}

fn folder_path(path: &str) -> String {
    path.chars()
        .map(|c| match c {
            c if breaks_line(c) => '?',
            '<' => '‹',
            '>' => '›',
            c => c,
        })
        .collect()
}

/// The folders of a multi-folder thread; empty for a single folder.
#[must_use]
pub fn workspace_instructions(policy: &RuntimePolicy) -> String {
    let Some(workspace) = policy
        .workspace
        .as_ref()
        .and_then(|value| Workspace::deserialize(value).ok())
        .filter(|workspace| !workspace.folders.is_empty())
    else {
        return String::new();
    };
    let mut lines = vec![
        "<workspace_folders>".to_owned(),
        "This project spans several folders. Each Git repository has its own history and branches: run Git commands inside the repository you change, and commit each one separately.".to_owned(),
    ];
    if let Some(cwd) = &policy.cwd {
        lines.push(format!("- Your working directory: {}", folder_path(cwd)));
    }
    const END: &str = "</workspace_folders>";
    // Room for the line that counts the folders left out.
    let mut budget = WORKSPACE_MAX_BYTES
        .saturating_sub(lines.join("\n").len() + 1 + END.len())
        .saturating_sub(32);
    let mut shown = 0;
    for folder in &workspace.folders {
        let kind = if folder.is_git_repository {
            "Git repository"
        } else {
            "folder"
        };
        let entry = format!(
            "- {} ({kind}): {}",
            folder_label(&folder.name),
            folder_path(&folder.path)
        );
        let Some(rest) = budget.checked_sub(entry.len() + 1) else {
            break;
        };
        budget = rest;
        lines.push(entry);
        shown += 1;
    }
    let hidden = workspace.folders.len() - shown;
    if hidden > 0 {
        lines.push(format!("- Not listed: {hidden} more"));
    }
    lines.push(END.to_owned());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use vanish_contracts::{ProviderInteractionMode, RuntimeMode};

    use super::*;

    fn policy(value: &Value) -> RuntimePolicy {
        RuntimePolicy {
            runtime_mode: RuntimeMode::FullAccess,
            interaction_mode: ProviderInteractionMode::Default,
            cwd: value["cwd"].as_str().map(str::to_owned),
            approval_policy: None,
            sandbox_policy: None,
            workspace: value.get("workspace").cloned(),
            environment: Default::default(),
        }
    }

    /// The texts as the TypeScript functions gave them.
    #[test]
    fn matches_the_typescript_text() -> Result<(), serde_json::Error> {
        let recorded: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/instructions.json"))?;
        let text = |key: &str| recorded[key].as_str().unwrap_or_default().to_owned();
        assert_eq!(PULL_REQUEST_LINKING_INSTRUCTIONS, text("linking"));
        assert_eq!(BROWSER_TOOL_INSTRUCTIONS, text("browser"));
        assert_eq!(DEVICE_TOOL_INSTRUCTIONS, text("device"));
        assert_eq!(
            DEVICE_TOOL_INSTRUCTIONS_WITH_TOOL_SEARCH,
            text("deviceToolSearch")
        );
        assert_eq!(
            orchestration_instructions(Orchestration::default()),
            text("orchestration")
        );
        let routed = Orchestration {
            native_subagents: true,
            theme_routing: true,
            widget_routing: true,
        };
        assert_eq!(
            orchestration_instructions(routed),
            text("orchestrationRouted")
        );
        for combo in recorded["combos"].as_array().into_iter().flatten() {
            let options = Orchestration {
                native_subagents: combo["native"] == true,
                theme_routing: combo["theme"] == true,
                widget_routing: combo["widget"] == true,
            };
            assert_eq!(
                serde_json::to_value(orchestration_sections(options))?,
                combo["sections"]
            );
        }
        for case in recorded["workspaces"].as_array().into_iter().flatten() {
            assert_eq!(
                workspace_instructions(&policy(&case["policy"])),
                case["text"].as_str().unwrap_or_default()
            );
        }
        for case in recorded["runtimes"].as_array().into_iter().flatten() {
            let input = &case["input"];
            let policy = input.get("runtimePolicy").map(policy);
            let runtime = Runtime {
                harness: input["harness"].as_str().unwrap_or_default(),
                model: input["model"].as_str(),
                model_name: input["modelName"].as_str(),
                reasoning_effort: input["reasoningEffort"].as_str(),
                without_pull_request_linking: input["pullRequestLinking"] == false,
                policy: policy.as_ref(),
            };
            assert_eq!(
                runtime_instructions(runtime),
                case["text"].as_str().unwrap_or_default()
            );
        }
        Ok(())
    }
}
