//! One answer from `codex exec`, read-only and ephemeral, without plugins, hooks or MCP servers.

use std::ffi::OsString;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use vanish_codex::{Launch, at_least};
use vanish_contracts::{
    ModelSelection, ProviderOptionSelectionValue, ServerProvider, ServerProviderModel,
};

use crate::run::{Command, Output};
use crate::{Error, Operation, Request};

const TIMEOUT: Duration = Duration::from_secs(180);
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const EFFORT: &str = "low";
/// `codex exec` marks other threads as the user's own before this version.
const THREAD_SOURCE_SINCE: (u64, u64, u64) = (0, 150, 0);
/// Strict config refuses the `daybreak` key before this version.
const DAYBREAK_SINCE: (u64, u64, u64) = (0, 161, 0);
/// Plugins and apps bring MCP servers. Codex also reads the older `connectors` key for apps.
const NO_PLUGINS: [&str; 6] = [
    "--config",
    "features.connectors=false",
    "--config",
    "features.plugins=false",
    "--config",
    "features.apps=false",
];

/// Which of the user's launch arguments a subcommand understands.
pub(crate) struct Accepted {
    switches: &'static [&'static str],
    with_value: &'static [&'static str],
    /// Features this app turns off: an `--enable` of one would win over our setting.
    off: &'static [&'static str],
}

pub(crate) const MCP_LIST: Accepted = Accepted {
    switches: &[],
    with_value: &["--config", "-c", "--enable", "--disable", "--profile", "-p"],
    off: &["apps", "connectors", "plugins"],
};
pub(crate) const EXEC: Accepted = Accepted {
    switches: &["--strict-config", "--oss"],
    with_value: &[
        "--config",
        "-c",
        "--enable",
        "--disable",
        "--local-provider",
        "--profile",
        "-p",
    ],
    off: &["apps", "connectors", "plugins", "hooks", "codex_hooks"],
};

impl Accepted {
    pub(crate) fn keep(&self, arguments: &[String]) -> Vec<String> {
        let mut kept = Vec::new();
        let mut arguments = arguments.iter().peekable();
        while let Some(argument) = arguments.next() {
            // `-ckey=value` is `-c key=value`.
            let argument = match (argument.get(..2), argument.get(2..)) {
                (Some(flag @ ("-c" | "-p")), Some(rest))
                    if !rest.is_empty() && !rest.starts_with('=') =>
                {
                    format!("{flag}={rest}")
                }
                _ => argument.clone(),
            };
            if self.switches.contains(&argument.as_str()) {
                kept.push(argument);
            } else if self.with_value.contains(&argument.as_str()) {
                let Some(value) = arguments.next_if(|value| !value.starts_with('-')) else {
                    continue;
                };
                if argument != "--enable" || !self.off.contains(&value.as_str()) {
                    kept.extend([argument, value.clone()]);
                }
            } else if let Some((flag, value)) = argument.split_once('=')
                && self.with_value.contains(&flag)
                && (flag != "--enable" || !self.off.contains(&value))
            {
                kept.push(argument);
            }
        }
        kept
    }
}

fn thread_source(operation: Operation) -> &'static str {
    match operation {
        Operation::ThreadTitle => "thread_title",
        Operation::CommitMessage => "commit_message",
        Operation::BranchName => "branch_name",
    }
}

/// Amazon Bedrock's names carry the maker.
fn family(slug: &str) -> &str {
    slug.strip_prefix("openai.")
        .filter(|slug| slug.starts_with("gpt-"))
        .unwrap_or(slug)
}

/// The model to ask, and whether it is another one than the user chose: a model the account
/// does not list is one it cannot run.
fn pick<'a>(models: &'a [ServerProviderModel], chosen: &'a str) -> (&'a str, bool) {
    let listed = || models.iter().filter(|model| !model.is_custom);
    let found = models
        .iter()
        .find(|model| model.slug == chosen)
        .or_else(|| listed().find(|model| family(&model.slug) == family(chosen)));
    if let Some(found) = found {
        return (&found.slug, false);
    }
    let other = listed()
        .find(|model| model.is_default == Some(true))
        .or_else(|| listed().find(|model| model.is_legacy != Some(true)))
        .or_else(|| listed().next());
    other.map_or((chosen, false), |other| (&other.slug, other.slug != chosen))
}

fn option<'a>(selection: &'a ModelSelection, id: &str) -> Option<&'a ProviderOptionSelectionValue> {
    let options = selection.options.iter().flat_map(|options| &options.0);
    options
        .filter(|option| option.id == id)
        .map(|option| &option.value)
        .next()
}

fn text_option<'a>(selection: &'a ModelSelection, id: &str) -> Option<&'a str> {
    match option(selection, id)? {
        ProviderOptionSelectionValue::Text(text) => Some(text),
        ProviderOptionSelectionValue::Flag(_) => None,
    }
}

fn service_tier(selection: &ModelSelection) -> Option<&str> {
    text_option(selection, "serviceTier").or_else(|| {
        (option(selection, "fastMode") == Some(&ProviderOptionSelectionValue::Flag(true)))
            .then_some("fast")
    })
}

struct Run<'a> {
    launch: &'a Launch,
    operation: Operation,
    cwd: &'a Path,
    deadline: Instant,
    stop: &'a CancellationToken,
}

impl Run<'_> {
    async fn codex(
        &self,
        args: Vec<OsString>,
        stdin: Option<&str>,
        limit: Duration,
    ) -> Result<Output, Error> {
        let command = Command {
            label: "Codex",
            program: self.launch.executable(),
            args,
            cwd: self.cwd,
            clear_env: false,
            env: self.launch.environment(),
            stdin: stdin.map(|text| text.as_bytes().to_vec()),
        };
        let deadline = self.deadline.min(Instant::now() + limit);
        command.run(self.operation, deadline, self.stop).await
    }

    /// The user's arguments a subcommand understands, then the settings the account needs.
    fn arguments(&self, accepted: &Accepted) -> Vec<String> {
        let mut arguments = accepted.keep(&self.launch.user_arguments());
        for setting in &self.launch.overrides {
            arguments.extend(["--config".to_owned(), setting.clone()]);
        }
        arguments
    }

    /// The names of the MCP servers that are on. No setting turns all of them off at once, and
    /// one left on could act on the prompt, so a failure here ends the request.
    async fn mcp_servers(&self) -> Result<Vec<String>, Error> {
        #[derive(Deserialize)]
        struct Server {
            name: String,
            enabled: bool,
        }

        let mut args = self.arguments(&MCP_LIST);
        args.extend(NO_PLUGINS.map(str::to_owned));
        args.extend(["mcp", "list", "--json"].map(str::to_owned));
        let args = args.into_iter().map(Into::into).collect();
        let listed = self.codex(args, None, LIST_TIMEOUT).await;
        let servers = match &listed {
            Ok(output) if output.succeeded() => {
                serde_json::from_str::<Vec<Server>>(&output.stdout).ok()
            }
            _ => None,
        };
        let Some(servers) = servers else {
            tracing::warn!("codex mcp list failed; text generation stops");
            return Err(self
                .operation
                .error("Codex could not list its MCP servers to turn them off for this request."));
        };
        Ok(servers
            .into_iter()
            .filter(|server| server.enabled)
            .map(|server| server.name)
            .collect())
    }

    /// The installed version, asked now: the program may have been replaced since it was looked at.
    async fn version(&self) -> Option<String> {
        static VERSION: LazyLock<Option<Regex>> =
            LazyLock::new(|| Regex::new(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?").ok());
        let output = self
            .codex(vec!["--version".into()], None, LIST_TIMEOUT)
            .await;
        let output = output.ok()?;
        let found = VERSION.as_ref()?.find(&output.stdout)?;
        output.succeeded().then(|| found.as_str().to_owned())
    }
}

/// `mcp_servers={…}` adds to the user's table, so each server is named to turn it off.
fn servers_off(names: &[String]) -> Option<[String; 2]> {
    if names.is_empty() {
        return None;
    }
    let off: Vec<String> = names
        .iter()
        .map(|name| format!("{}={{enabled=false}}", Value::from(name.as_str())))
        .collect();
    Some([
        "--config".to_owned(),
        format!("mcp_servers={{{}}}", off.join(",")),
    ])
}

pub(crate) async fn run(
    launch: &Launch,
    account: Option<&ServerProvider>,
    selection: &ModelSelection,
    request: &Request,
    stop: &CancellationToken,
) -> Result<Value, Error> {
    static MCP_TABLE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"\bmcp_servers\s*=").ok());

    let operation = request.operation;
    let unwritten = |_: std::io::Error| operation.error("Failed to write temp file");
    // Codex cannot open a path through a linked temporary folder.
    let folder = tempfile::Builder::new()
        .prefix("vanish-codex-")
        .tempdir()
        .map_err(unwritten)?;
    let path = dunce::canonicalize(folder.path()).map_err(unwritten)?;
    let (schema, answer) = (path.join("schema.json"), path.join("answer.json"));
    tokio::fs::write(&schema, request.schema)
        .await
        .map_err(unwritten)?;
    tokio::fs::write(&answer, "").await.map_err(unwritten)?;

    let models = account.map_or(&[][..], |account| &account.models);
    let (model, is_other) = pick(models, &selection.model);
    // The options were chosen for the other model.
    let effort = text_option(selection, "reasoningEffort")
        .filter(|_| !is_other)
        .unwrap_or(EFFORT);
    // Plan sign-ins that our own token provider serves have no tiers.
    let tier = service_tier(selection).filter(|_| !is_other && launch.overrides.is_empty());

    let run = Run {
        launch,
        operation,
        cwd: &request.cwd,
        deadline: Instant::now() + TIMEOUT,
        stop,
    };
    let servers = run.mcp_servers().await?;
    let off = servers_off(&servers);
    let own = run.arguments(&EXEC);
    let knows_daybreak = !own.iter().any(|argument| argument == "--strict-config")
        || run
            .version()
            .await
            .is_some_and(|version| at_least(&version, DAYBREAK_SINCE));
    // A table in the user's arguments replaces ours.
    let own_table = MCP_TABLE
        .as_ref()
        .is_some_and(|table| own.iter().any(|argument| table.is_match(argument)));

    let mut args = vec!["exec".to_owned()];
    // Before the user's arguments: a later table would replace the servers they define.
    args.extend(off.iter().flatten().cloned());
    args.extend(own);
    args.extend(NO_PLUGINS.map(str::to_owned));
    args.extend(off.iter().filter(|_| own_table).flatten().cloned());
    // After them, so that none of them turns a server on again. Codex splits a key at dots and at
    // the first `=`, so other names have the table alone.
    for name in servers.iter().filter(|name| !name.contains(['.', '='])) {
        args.extend([
            "--config".to_owned(),
            format!("mcp_servers.{name}.enabled=false"),
        ]);
    }
    let mut add = |more: &[&str]| args.extend(more.iter().map(|&argument| argument.to_owned()));
    add(&["--ephemeral"]);
    let version = account.and_then(|account| match &account.installed_version {
        Some(installed) => installed.as_deref(),
        None => account.version.as_deref(),
    });
    if version.is_some_and(|version| at_least(version, THREAD_SOURCE_SINCE)) {
        add(&["--thread-source", thread_source(operation)]);
    }
    add(&["--skip-git-repo-check", "-s", "read-only"]);
    add(&["--model", model]);
    add(&["--config", &format!("model_reasoning_effort=\"{effort}\"")]);
    // `hooks` wins over its older name `codex_hooks`.
    add(&["--config", "features.codex_hooks=false"]);
    add(&["--config", "features.hooks=false"]);
    if knows_daybreak {
        // The user's own setting fails models without it.
        add(&["--config", "daybreak=false"]);
    }
    if let Some(tier) = tier {
        add(&["--config", &format!("service_tier=\"{tier}\"")]);
    }
    let mut args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    args.extend(["--output-schema".into(), schema.into_os_string()]);
    args.extend([
        "--output-last-message".into(),
        answer.clone().into_os_string(),
    ]);
    for attachment in &request.attachments {
        if let Some(path) = &attachment.image
            && path.is_absolute()
            && path.is_file()
        {
            args.extend(["--image".into(), path.clone().into_os_string()]);
        }
    }
    args.push("-".into());

    let output = run.codex(args, Some(&request.prompt), TIMEOUT).await?;
    if !output.succeeded() {
        return Err(output.failure(operation, "Codex", None));
    }
    let answer = tokio::fs::read_to_string(&answer)
        .await
        .map_err(|_| operation.error("Failed to read Codex output file."))?;
    serde_json::from_str(&answer).map_err(|_| operation.invalid_answer("Codex"))
}
