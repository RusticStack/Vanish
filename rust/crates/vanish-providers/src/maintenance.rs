//! Whether a program has a newer version, and updating it when the user asks. Replaces
//! `maintenanceResolver.ts`, `providerMaintenanceRunner.ts` and what drivers added to them.
//!
//! A program is updated by its owner only: by itself when it is the vendor's own installation, by
//! npm when npm installed it. Everything else is left to the user, with the reason shown.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use vanish_contracts::{
    ProviderDriverKind, ProviderInstanceId, ServerProvider, ServerProviderAuthStatus as Auth,
    ServerProviderCompatibilityStatus as Compatibility, ServerProviderState as State,
    ServerProviderUpdateError, ServerProviderUpdateInput, ServerProviderUpdateState,
    ServerProviderUpdateStatus as Status, ServerProviderUpdatedPayload,
    ServerProviderVersionAdvisory, ServerProviderVersionAdvisoryStatus as Advisory,
};

use crate::autoupdate::Quiet;
use crate::env::{self, Env};
use crate::instances::Driver;
use crate::process::{self, Output, Tree};
use crate::registry::{Account, Providers, Update, lock};
use crate::skills::claude::release_channel;
use crate::snapshot::now;
use crate::{compat, regex, version};

const FOUND_KEPT: Duration = Duration::from_secs(60 * 60);
const MISSING_KEPT: Duration = Duration::from_secs(60);
/// For a program that npm did not install: found or not.
const OWN_KEPT: Duration = Duration::from_secs(6 * 60 * 60);
/// How old an answer may be to replace a program without being asked.
const JUST_ASKED: Duration = Duration::from_secs(10 * 60);
const LOOKUP_LIMIT: Duration = Duration::from_secs(60);
/// How long an update waits for work that uses the program.
const DRAIN: Duration = Duration::from_secs(5);
/// Every step an installer reports goes to all clients.
const PROGRESS_EVERY: Duration = Duration::from_secs(1);
const PROGRESS_LENGTH: usize = 200;
const MAX_OUTPUT: usize = 10_000;

const BUSY: &str = "Active turns or a running server are using this provider. Finish or stop them, then try updating again.";
const CHANGED: &str = "Provider installation changed. Refresh and try again.";
const INCOMPATIBLE: &str = "The latest provider version is incompatible with this Vanish release. Review provider settings.";

regex!(NPM_CODE, r"^npm (error|ERR!) code E");
regex!(
    NPM_DETAIL,
    r"^npm (error|ERR!)( (code|syscall|path|dest|errno|file) | A complete log of this run|$)"
);
regex!(ERROR_CODE, r"\bE[A-Z]{3,}: ");
regex!(COLORS, r"\x1b\[[0-9;:]*m");
regex!(PLAIN_VERSION, r"^\d+\.\d+\.\d+$");
regex!(
    WINGET,
    r"/winget/(links|packages/anthropic\.claudecode_[^/]+)/claude\.exe$"
);
regex!(
    CHOCOLATEY,
    r"/chocolatey/(bin|lib/claude-code/tools)/claude\.exe$"
);
regex!(HOMEBREW, r"/(cellar|caskroom)/([^/]+)/[^/]+/");

/// The command that updates a program.
#[derive(Debug, Clone, PartialEq)]
struct Command {
    program: String,
    arguments: Vec<String>,
    /// Variables set or removed for it.
    env: Vec<(&'static str, Option<String>)>,
}

impl Command {
    /// As the user would type it.
    fn shown(&self) -> String {
        let quoted = |word: &str| {
            let plain = word.chars().all(|c| {
                c.is_alphanumeric() || "_./:@=-".contains(c) || (cfg!(windows) && c == '\\')
            });
            match (plain, cfg!(windows)) {
                (true, _) => word.to_owned(),
                (false, true) => format!("'{}'", word.replace('\'', "''")),
                (false, false) => format!("'{}'", word.replace('\'', r"'\''")),
            }
        };
        let program = quoted(&self.program);
        // PowerShell takes a quoted program for text without this.
        let call = if cfg!(windows) && program != self.program {
            "& "
        } else {
            ""
        };
        let words: Vec<String> = self.arguments.iter().map(|word| quoted(word)).collect();
        format!("{call}{program} {}", words.join(" "))
            .trim_end()
            .to_owned()
    }

    fn short(&self) -> String {
        let name = self
            .program
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&self.program);
        format!("{name} {}", self.arguments.join(" "))
    }
}

/// How an account's program can be updated.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Plan {
    update: Option<Command>,
    /// The folder npm keeps the program's package in.
    npm: Option<PathBuf>,
    /// The tag that npm gives the version the program's own updater installs.
    channel: Option<&'static str>,
    /// What the user can run themselves.
    manual: Option<String>,
    pub(crate) path: Option<PathBuf>,
}

fn package(driver: Driver) -> Option<&'static str> {
    match driver {
        Driver::Claude => Some("@anthropic-ai/claude-code"),
        Driver::Codex => Some("@openai/codex"),
        Driver::Antigravity | Driver::Replay => None,
    }
}

fn normal(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/").to_lowercase();
    text.strip_prefix("//?/").map(str::to_owned).unwrap_or(text)
}

/// Where a `codex` of OpenAI's own installer belongs; its updater needs to be told.
fn codex_home(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let at = text
        .replace('\\', "/")
        .to_ascii_lowercase()
        .rfind("/packages/standalone/")?;
    (at > 0).then(|| text[..at].to_owned())
}

/// The updater of a program its vendor's own installer put there.
fn own_updater(driver: Driver, program: &Path, real: &Path, env: &Env) -> Option<Command> {
    let update = |variables| Command {
        program: program.to_string_lossy().into_owned(),
        arguments: vec!["update".to_owned()],
        env: variables,
    };
    let either =
        |test: &dyn Fn(&str) -> bool| [program, real].iter().any(|path| test(&normal(path)));
    match driver {
        // A plain file at ~/.local/bin/claude is somebody's wrapper, which the updater cannot see.
        Driver::Claude => either(&|path| {
            path.ends_with("/.local/bin/claude.exe")
                || path.contains("/.local/share/claude/")
                || path.contains("/claude/versions/")
        })
        .then(|| update(Vec::new())),
        Driver::Codex => {
            let home = codex_home(real).or_else(|| codex_home(program))?;
            Some(update(vec![("CODEX_HOME", Some(home))]))
        }
        Driver::Antigravity => {
            let folder = env::vendor_folders(env).into_iter().find(|folder| {
                normal(folder).ends_with(if cfg!(windows) {
                    "/agy/bin"
                } else {
                    "/.local/bin"
                })
            })?;
            let own = folder.join(if cfg!(windows) { "agy.exe" } else { "agy" });
            let own = std::fs::canonicalize(&own).unwrap_or(own);
            (normal(&own) == normal(real))
                .then(|| update(vec![("AGY_CLI_DISABLE_AUTO_UPDATE", None)]))
        }
        Driver::Replay => None,
    }
}

/// The prefix of the npm that installed the program globally.
fn npm_prefix(program: &Path, real: &Path, package: &str) -> Option<PathBuf> {
    let text = real.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let slashes = text.replace('\\', "/").to_ascii_lowercase();
    if !cfg!(windows) {
        let at = slashes.rfind(&format!("/lib/node_modules/{package}/"))?;
        let prefix = &slashes[..at];
        // Other tools keep packages in the same layout.
        let foreign = prefix.contains("/node_modules/")
            || prefix.contains("/mise/installs/") && !prefix.contains("/mise/installs/node/");
        return (!foreign).then(|| PathBuf::from(if at == 0 { "/" } else { &text[..at] }));
    }
    let manifest = |prefix: &Path| {
        prefix
            .join("node_modules")
            .join(package.replace('/', "\\"))
            .join("package.json")
            .is_file()
    };
    let beside = program.parent()?;
    if manifest(beside) {
        return Some(beside.to_owned());
    }
    // Only a global package has its launcher beside node_modules.
    let at = slashes.find(&format!("/node_modules/{package}/"))?;
    let prefix = Path::new(&text[..at]);
    let launcher = prefix.join(real.file_stem()?).with_extension("cmd");
    (launcher.is_file() && manifest(prefix)).then(|| prefix.to_owned())
}

/// Finds out who owns a program. Reads the disk.
fn plan(driver: Driver, program: &str, env: &Env) -> Plan {
    let Some(program) = process::locate(program, env) else {
        return Plan::default();
    };
    let Ok(real) = std::fs::canonicalize(&program) else {
        return Plan::default();
    };
    let shown = PathBuf::from(real.to_string_lossy().trim_start_matches(r"\\?\"));
    let manual = |command: Option<String>| Plan {
        manual: command,
        path: Some(shown.clone()),
        ..Plan::default()
    };
    let paths = [normal(&program), normal(&real)];
    let any = |test: &dyn Fn(&str) -> bool| paths.iter().any(|path| test(path));
    if any(&|path| WINGET.is_match(path)) {
        return manual(Some("winget upgrade Anthropic.ClaudeCode".to_owned()));
    }
    if any(&|path| CHOCOLATEY.is_match(path)) {
        return manual(Some("choco upgrade claude-code".to_owned()));
    }
    if any(&|path| path.starts_with("/nix/store/")) {
        return manual(None);
    }
    let latest = package(driver).map(|package| format!("{package}@latest"));
    let with = |command: &str| {
        latest
            .as_ref()
            .map(|package| format!("{command} {package}"))
    };
    // Launchers of these managers hide who the program really belongs to.
    if any(&|path| {
        path.contains("/mise/shims/")
            || (path.contains("/mise/installs/") && !path.contains("/mise/installs/node/"))
    }) {
        return manual(None);
    }
    if any(&|path| path.contains("/.bun/bin/")) {
        return manual(with("bun i -g"));
    }
    if any(&|path| path.contains("/pnpm/")) {
        return manual(with("pnpm add -g"));
    }
    if any(&|path| path.contains("/yarn/global/") || path.contains("/yarn/data/global/")) {
        return manual(with("yarn global add"));
    }
    if any(&|path| path.contains("/volta/") || path.contains("/.volta/")) {
        return manual(with("volta install"));
    }
    let npm =
        package(driver).and_then(|package| Some((package, npm_prefix(&program, &real, package)?)));
    if let Some((package, prefix)) = npm {
        return Plan {
            update: Some(npm_install(package, &prefix, "latest")),
            npm: Some(prefix),
            ..manual(None)
        };
    }
    if let Some(update) = own_updater(driver, &program, &real, env) {
        return Plan {
            update: Some(update),
            channel: match driver {
                Driver::Claude => Some(release_channel(env)),
                Driver::Codex => Some("latest"),
                Driver::Antigravity | Driver::Replay => None,
            },
            ..manual(None)
        };
    }
    let brew = HOMEBREW
        .captures(&paths[1])
        .and_then(|found| Some(found.get(2)?.as_str().to_owned()));
    manual(brew.map(|formula| format!("brew upgrade {formula}")))
}

fn npm_install(package: &str, prefix: &Path, wanted: &str) -> Command {
    Command {
        program: "npm".to_owned(),
        arguments: vec![
            "install".to_owned(),
            "-g".to_owned(),
            "--prefix".to_owned(),
            prefix.to_string_lossy().into_owned(),
            // npm 12 asks before a package may put its program in place; older ones ignore this.
            format!("--allow-scripts={package}"),
            format!("{package}@{wanted}"),
        ],
        env: Vec::new(),
    }
}

async fn ask_npm(env: &Env, arguments: &[&str]) -> Option<Value> {
    let npm = process::find("npm", env);
    let command = process::command(&npm, arguments, env, &std::env::temp_dir());
    let output = process::run(command, LOOKUP_LIMIT)
        .await
        .inspect_err(|error| tracing::debug!(%error, "npm did not answer"))
        .ok()?;
    // Two of the questions exit with 1 when they have something to report.
    matches!(output.code, Some(0 | 1)).then_some(())?;
    if output.stdout.trim().is_empty() {
        return Some(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str(&output.stdout).ok()
}

/// The version behind a tag of a package that npm did not install here.
async fn npm_published(package: &str, tag: &str, env: &Env) -> Option<String> {
    process::locate("npm", env)?;
    let package = format!("{package}@{tag}");
    let version = ask_npm(env, &["view", "--global", "--json", &package, "version"]).await?;
    version
        .as_str()
        .filter(|version| PLAIN_VERSION.is_match(version))
        .map(str::to_owned)
}

/// The version npm would install: its own answer respects the user's minimum release age.
async fn npm_latest(package: &str, prefix: &Path, env: &Env) -> Option<String> {
    let prefix = prefix.to_string_lossy();
    let ask = async |arguments: &[&str]| ask_npm(env, arguments).await;
    let outdated = ask(&["outdated", "-g", "--prefix", &prefix, "--json", package]).await?;
    if outdated.get("error").is_some() {
        return None;
    }
    let entry = &outdated[package];
    let entry = if entry.is_array() { &entry[0] } else { entry };
    if let Some(latest) = entry["latest"].as_str() {
        return Some(latest.to_owned());
    }
    // Nothing to report means that the installed version is the newest.
    let listed = ask(&[
        "ls", "-g", "--prefix", &prefix, "--depth", "0", "--json", package,
    ])
    .await?;
    listed["dependencies"][package]["version"]
        .as_str()
        .map(str::to_owned)
}

/// When npm was asked for the newest version, and what is known since.
#[derive(Debug, Clone)]
struct Known {
    asked: Instant,
    version: Option<String>,
}

/// Why a version is wanted, which decides whether npm is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Want {
    /// It is shown when it is known.
    Show,
    /// A person looks at the accounts, or updates run by themselves.
    Compare,
    /// An update is about to start.
    Install,
}

/// What is known about newer versions, and the updates that run.
#[derive(Debug, Default)]
pub(crate) struct Maintenance {
    /// By the npm prefix and the package, or by the package and its tag.
    latest: tokio::sync::Mutex<HashMap<PathBuf, Known>>,
    /// One installer at a time: they lock each other out.
    turn: tokio::sync::Mutex<()>,
    running: Mutex<Vec<Driver>>,
}

impl Maintenance {
    pub(crate) async fn plan(&self, account: &Account) -> Plan {
        let (driver, program, env) = (
            account.driver(),
            account.program_name(),
            account.environment().clone(),
        );
        tokio::task::spawn_blocking(move || plan(driver, &program, &env))
            .await
            .unwrap_or_else(|error| {
                tracing::error!(%error, "could not find out who installed a program");
                Plan::default()
            })
    }

    async fn latest(&self, driver: Driver, plan: &Plan, env: &Env, want: Want) -> Option<Known> {
        let package = package(driver)?;
        // Held while asking, so that several accounts of one program ask once.
        let mut latest = self.latest.lock().await;
        let asked = Instant::now();
        if let Some(prefix) = &plan.npm {
            let key = prefix.join(package);
            let known = latest.get(&key).filter(|known| {
                let kept = if known.version.is_some() {
                    FOUND_KEPT
                } else {
                    MISSING_KEPT
                };
                want != Want::Install && known.asked.elapsed() < kept
            });
            if let Some(known) = known {
                return Some(known.clone());
            }
            let version = npm_latest(package, prefix, env).await;
            let known = Known { asked, version };
            latest.insert(key, known.clone());
            return Some(known);
        }
        let tag = plan.channel?;
        let key = PathBuf::from(format!("{package}@{tag}"));
        let known = latest.get(&key).cloned();
        if want == Want::Show
            || known
                .as_ref()
                .is_some_and(|known| known.asked.elapsed() < OWN_KEPT)
        {
            return known;
        }
        // Noted before the answer: a question that is given up counts too.
        let version = known.and_then(|known| known.version);
        latest.insert(key.clone(), Known { asked, version });
        let found = npm_published(package, tag, env).await;
        let known = latest.get_mut(&key)?;
        known.version = found.or(known.version.take());
        Some(known.clone())
    }

    /// Whether the account's program is up to date and how to update it. Newer versions are
    /// looked up only when `allowed`.
    pub(crate) async fn advise(
        &self,
        account: &Account,
        provider: &ServerProvider,
        allowed: bool,
        want: Want,
    ) -> Option<ServerProviderVersionAdvisory> {
        if account.driver() == Driver::Replay {
            return None;
        }
        let plan = self.plan(account).await;
        let latest = if allowed && provider.version.is_some() {
            self.latest(account.driver(), &plan, account.environment(), want)
                .await
                .and_then(|known| known.version)
        } else {
            None
        };
        Some(advisory(provider, &plan, latest))
    }
}

fn advisory(
    provider: &ServerProvider,
    plan: &Plan,
    latest: Option<String>,
) -> ServerProviderVersionAdvisory {
    let (status, message) = match (&provider.version, &latest) {
        (Some(current), Some(latest)) if version::compare(current, latest).is_lt() => {
            let message = match (&plan.update, &plan.path) {
                (Some(_), _) => "Install the update now or review provider settings.".to_owned(),
                (None, Some(path)) => format!(
                    "Version {latest} is out. Vanish runs {}; update it with the app or tool that installed it.",
                    path.display()
                ),
                (None, None) => {
                    format!(
                        "Version {latest} is out. Update it with the app or tool that installed it."
                    )
                }
            };
            (Advisory::BehindLatest, Some(message))
        }
        (Some(_), Some(_)) => (Advisory::Current, None),
        _ => (Advisory::Unknown, None),
    };
    ServerProviderVersionAdvisory {
        status,
        current_version: provider.version.clone(),
        latest_version: latest,
        update_command: plan
            .update
            .as_ref()
            .map(Command::shown)
            .or_else(|| plan.manual.clone()),
        can_update: plan.update.is_some(),
        can_install_version: Some(plan.npm.is_some()),
        checked_at: Some(now()),
        message,
    }
}

fn progress_line(line: &str) -> Option<String> {
    let text = vanish_ansi::normalize(line).text;
    let text = COLORS.replace_all(&text, "");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    if text.chars().count() <= PROGRESS_LENGTH {
        return Some(text);
    }
    let short: String = text.chars().take(PROGRESS_LENGTH - 1).collect();
    Some(format!("{short}…"))
}

/// The line that best says what went wrong. Installers often follow their error with hints; npm
/// puts its error after a block of details.
fn failure(output: &Output) -> String {
    let lines = |text: &str| -> Vec<String> {
        text.split(['\n', '\r']).filter_map(progress_line).collect()
    };
    let streams = [lines(&output.stderr), lines(&output.stdout)];
    let last = |test: &dyn Fn(&String) -> bool| {
        streams
            .iter()
            .find_map(|lines| lines.iter().rfind(|line| test(line)).cloned())
    };
    let npm = streams[0]
        .iter()
        .position(|line| NPM_CODE.is_match(line))
        .and_then(|at| {
            streams[0][at + 1..]
                .iter()
                .find(|line| !NPM_DETAIL.is_match(line))
                .cloned()
        });
    let reason = npm
        .or_else(|| last(&|line| ERROR_CODE.is_match(line) && !line.contains("ERROR: ")))
        .or_else(|| {
            last(&|line| {
                let lower = line.to_lowercase();
                (lower.contains("error") || lower.contains("fail"))
                    && !line.contains("A complete log of this run can be found")
            })
        })
        .or_else(|| last(&|_| true));
    let summary = match output.code {
        Some(code) if code != 0 => format!("Update command exited with code {code}"),
        _ => "Update command failed".to_owned(),
    };
    reason.map_or_else(
        || format!("{summary}."),
        |reason| format!("{summary}: {reason}"),
    )
}

fn printed(output: &Output) -> Option<String> {
    let both: Vec<&str> = [output.stderr.trim(), output.stdout.trim()]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect();
    (!both.is_empty()).then(|| both.join("\n\n").chars().take(MAX_OUTPUT).collect())
}

/// How an update ended.
struct End {
    status: Status,
    message: String,
    output: Option<String>,
}

/// An update that nobody asked for. It is left out when the program is in use.
struct Quietly {
    /// The version that waited long enough.
    version: String,
    quiet: Arc<dyn Quiet>,
}

impl End {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            status: Status::Failed,
            message: message.into(),
            output: None,
        }
    }
}

impl Providers {
    /// Updates a program on the user's command and waits for the end. The update goes on when the
    /// caller goes away: an installer cut off half-way leaves nothing that works.
    ///
    /// # Errors
    ///
    /// When there is nothing Vanish can update, or an update runs already.
    pub async fn update_program(
        &self,
        input: &ServerProviderUpdateInput,
    ) -> Result<ServerProviderUpdatedPayload, ServerProviderUpdateError> {
        let refused = |reason: &str| ServerProviderUpdateError {
            tag: Default::default(),
            provider: input.provider.clone(),
            reason: reason.to_owned(),
            cause: None,
        };
        let unsupported = || refused("This provider does not support one-click updates.");
        let id = match &input.instance_id {
            Some(id) => id.clone(),
            None => ProviderInstanceId::new(input.provider.as_str()).map_err(|_| unsupported())?,
        };
        let account = self
            .account(&id)
            .filter(|account| is_driver(account, &input.provider))
            .ok_or_else(unsupported)?;
        let plan = self.0.maintenance.plan(&account).await;
        if plan.update.is_none() {
            return Err(unsupported());
        }
        let Some(running) = self.begin_update(account.driver()) else {
            return Err(refused("An update is already running for this provider."));
        };
        let (providers, target) = (self.clone(), input.target_version.clone());
        let work = tokio::spawn(async move {
            let _running = running;
            providers.show_update(&account, plan, target, None).await;
        });
        if let Err(error) = work.await {
            tracing::error!(%error, "an update broke off");
            return Err(refused("Update command failed."));
        }
        Ok(ServerProviderUpdatedPayload {
            providers: self.snapshots().to_vec(),
        })
    }

    fn begin_update(&self, driver: Driver) -> Option<Running> {
        let mut running = lock(&self.0.maintenance.running);
        if running.contains(&driver) {
            return None;
        }
        running.push(driver);
        Some(Running(self.clone(), driver))
    }

    /// Updates a program to `version` when nothing uses it, and shows nothing until it starts.
    /// Tells whether it started. Like any update it goes on when the caller goes away.
    pub(crate) async fn update_quietly(
        &self,
        account: &Arc<Account>,
        version: &str,
        quiet: &Arc<dyn Quiet>,
    ) -> bool {
        let plan = self.0.maintenance.plan(account).await;
        if plan.update.is_none() {
            return false;
        }
        let Some(running) = self.begin_update(account.driver()) else {
            return false;
        };
        let quietly = Quietly {
            version: version.to_owned(),
            quiet: Arc::clone(quiet),
        };
        let (providers, account) = (self.clone(), Arc::clone(account));
        let work = tokio::spawn(async move {
            let _running = running;
            providers
                .show_update(&account, plan, None, Some(&quietly))
                .await
        });
        work.await.unwrap_or_else(|error| {
            tracing::error!(%error, "an update broke off");
            true
        })
    }

    /// Tells whether the update started, which only a quiet one may not.
    async fn show_update(
        &self,
        account: &Arc<Account>,
        plan: Plan,
        target: Option<String>,
        quietly: Option<&Quietly>,
    ) -> bool {
        // The other accounts of the same program show its progress too.
        let mut shown = vec![account.id().clone()];
        let mut sharing = vec![account.clone()];
        for other in self.accounts() {
            if other.driver() == account.driver() && !Arc::ptr_eq(&other, account) {
                let same = self.0.maintenance.plan(&other).await.path == plan.path;
                if same {
                    shown.extend(other.enabled().then(|| other.id().clone()));
                    sharing.push(other);
                }
            }
        }
        let show = |status, started: Option<&String>, finished, message: String, output| {
            let state = ServerProviderUpdateState {
                status,
                started_at: started.cloned(),
                finished_at: finished,
                message: Some(message),
                output,
            };
            self.set_update(
                &shown,
                Some(&Update {
                    state,
                    target: target.clone(),
                }),
            );
        };
        let turn = match self.0.maintenance.turn.try_lock() {
            Ok(turn) => turn,
            Err(_) if quietly.is_some() => return false,
            Err(_) => {
                show(
                    Status::Queued,
                    None,
                    None,
                    "Waiting for another provider update to finish.".to_owned(),
                    None,
                );
                self.0.maintenance.turn.lock().await
            }
        };
        let started = now();
        let say = |message: String| show(Status::Running, Some(&started), None, message, None);
        let end = self
            .run_update(account, &sharing, &plan, target.as_deref(), quietly, &say)
            .await;
        drop(turn);
        let Some(end) = end else {
            return false;
        };
        show(
            end.status,
            Some(&started),
            Some(now()),
            end.message,
            end.output,
        );
        true
    }

    /// Nothing when a quiet update has to wait for a better time.
    async fn run_update(
        &self,
        account: &Arc<Account>,
        sharing: &[Arc<Account>],
        plan: &Plan,
        target: Option<&str>,
        quietly: Option<&Quietly>,
        say: &(dyn Fn(String) + Sync),
    ) -> Option<End> {
        let maintenance = &self.0.maintenance;
        if quietly.is_none() {
            say("Checking for the latest version".to_owned());
        }
        let environment = account.environment();
        let known = maintenance
            .latest(account.driver(), plan, environment, Want::Install)
            .await;
        if let Some(quietly) = quietly
            && !known.as_ref().is_some_and(|known| {
                known.version.as_ref() == Some(&quietly.version)
                    && known.asked.elapsed() < JUST_ASKED
            })
        {
            return None;
        }
        let latest = known.and_then(|known| known.version);
        let candidate = target.or(latest.as_deref());
        let rating = compat::rate(account.driver().kind(), candidate);
        let status = rating.as_ref().map(|rating| rating.status);
        let command = match (target, package(account.driver()), &plan.npm) {
            (None, ..) => plan.update.clone(),
            (Some(target), Some(package), Some(prefix)) if PLAIN_VERSION.is_match(target) => {
                Some(npm_install(package, prefix, target))
            }
            _ => None,
        };
        let recommended = rating
            .as_ref()
            .and_then(|rating| rating.recommended_version.as_deref());
        if target.is_some()
            && (command.is_none()
                || recommended != target
                || status != Some(Compatibility::Supported))
        {
            return Some(End::failed(
                "This version is no longer recommended or this installer cannot install a specific version. Refresh provider settings.",
            ));
        }
        if matches!(
            status,
            Some(Compatibility::Broken | Compatibility::Unsupported)
        ) {
            return quietly.is_none().then(|| End::failed(INCOMPATIBLE));
        }
        let Some(command) = command else {
            return Some(End::failed(CHANGED));
        };
        // What is known of a program that npm did not install can be hours old: its own updater
        // knows better when a person asks for it.
        if target.is_none()
            && (plan.npm.is_some() || quietly.is_some())
            && let Some(latest) = &latest
        {
            self.refresh_account(account.id()).await;
            let current = self.snapshot(account.id()).is_some_and(|provider| {
                provider.installed
                    && provider.status != State::Error
                    && provider
                        .version
                        .is_some_and(|version| version::compare(&version, latest).is_ge())
            });
            if current {
                return quietly.is_none().then(|| End {
                    status: Status::Succeeded,
                    message: "Already up to date.".to_owned(),
                    output: None,
                });
            }
        }

        let busy = || quietly.is_none().then(|| End::failed(BUSY));
        let (wait, _nobody_works) = if let Some(quietly) = quietly {
            (Duration::ZERO, Some(quietly.quiet.quiet().await?))
        } else {
            say("Waiting for running provider work to finish.".to_owned());
            (DRAIN, None)
        };
        let ids: Vec<ProviderInstanceId> =
            sharing.iter().map(|account| account.id().clone()).collect();
        if self.has_working_sessions(&ids, wait).await {
            return busy();
        }
        let output = {
            let Some(program) = self.program(account.driver()) else {
                return Some(End::failed(CHANGED));
            };
            let Ok(_changing) = tokio::time::timeout(wait, program.write()).await else {
                return busy();
            };
            // The wait can have been long.
            if maintenance.plan(account).await != *plan {
                return quietly.is_none().then(|| End::failed(CHANGED));
            }
            self.close_sessions(&ids, "Updating the provider.").await;
            for account in sharing {
                account.release().await;
            }
            say(format!("Running {}", command.short()));
            let last = Mutex::new(Instant::now());
            let progress = |line: &str| {
                let mut last = lock(&last);
                if last.elapsed() >= PROGRESS_EVERY
                    && let Some(line) = progress_line(line)
                {
                    *last = Instant::now();
                    say(line);
                }
            };
            let mut env = account.environment().clone();
            for (name, value) in &command.env {
                env::set(&mut env, name, value.clone());
            }
            let words: Vec<&str> = command.arguments.iter().map(String::as_str).collect();
            let program = process::find(&command.program, &env);
            let command = process::command(&program, &words, &env, &std::env::temp_dir());
            // Without a limit: a stopped installer leaves the program half replaced.
            let done = async { Tree::spawn(command)?.finish(progress).await };
            match done.await {
                Ok(output) => output,
                Err(error) => {
                    tracing::warn!(%error, "an update command did not run");
                    return Some(End::failed(format!(
                        "Failed to run update command {}: {error}",
                        program.display()
                    )));
                }
            }
        };
        let printed = printed(&output);
        if output.code != Some(0) {
            tracing::warn!(
                code = output.code,
                command = command.short(),
                "an update command failed"
            );
            return Some(End {
                output: printed,
                ..End::failed(failure(&output))
            });
        }
        say("Verifying the installed version".to_owned());
        self.refresh_driver(account.driver()).await;
        let (status, message) = self.verify(account.id(), target, latest.as_deref());
        Some(End {
            status,
            message,
            output: printed,
        })
    }

    fn verify(
        &self,
        id: &ProviderInstanceId,
        target: Option<&str>,
        latest: Option<&str>,
    ) -> (Status, String) {
        let provider = self.snapshot(id);
        let Some(provider) = provider.filter(|provider| provider.installed) else {
            return (
                Status::Unchanged,
                "Update command completed, but Vanish could not verify the provider version."
                    .to_owned(),
            );
        };
        let signed_out =
            provider.auth.status == Auth::Unauthenticated && provider.version.is_some();
        let wrong = target.is_some_and(|target| {
            provider
                .version
                .as_deref()
                .is_some_and(|version| version.trim_start_matches('v') != target)
        });
        if (provider.status == State::Error && !signed_out) || wrong {
            let message = match provider
                .message
                .as_deref()
                .map(str::trim)
                .filter(|_| !wrong)
            {
                Some(reason) => {
                    format!("Update command completed, but the provider cannot start: {reason}")
                }
                None => {
                    "Update command completed, but Vanish could not verify the provider version."
                        .to_owned()
                }
            };
            return (Status::Unchanged, message);
        }
        let old = target.is_none()
            && provider
                .version
                .as_deref()
                .zip(latest)
                .is_some_and(|(version, latest)| version::compare(version, latest).is_lt());
        if old {
            let message =
                "Update command completed, but Vanish still detects an outdated provider version.";
            return (Status::Unchanged, message.to_owned());
        }
        (Status::Succeeded, "Provider updated.".to_owned())
    }
}

fn is_driver(account: &Account, kind: &ProviderDriverKind) -> bool {
    account.driver().kind() == kind.as_str()
}

/// Ends the mark of a running update, also when it breaks off.
struct Running(Providers, Driver);

impl Drop for Running {
    fn drop(&mut self) {
        lock(&self.0.0.maintenance.running).retain(|driver| *driver != self.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(stderr: &str, stdout: &str) -> Output {
        Output {
            code: Some(1),
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
        }
    }

    #[test]
    fn a_failed_update_names_its_reason() {
        let npm = "npm error code EACCES\nnpm error syscall rename\nnpm error path /usr/lib\nnpm error errno -13\nnpm error Error: EACCES: permission denied\nnpm error A complete log of this run can be found in: x";
        for (output, expected) in [
            (
                output(npm, ""),
                "npm error Error: EACCES: permission denied",
            ),
            (
                output("Error: no space left\nTry running claude doctor", ""),
                "Error: no space left",
            ),
            (
                output("", "\u{1b}[31mdownload failed\u{1b}[0m\nbye"),
                "download failed",
            ),
            (output("", "bye"), "bye"),
        ] {
            assert_eq!(
                failure(&output),
                format!("Update command exited with code 1: {expected}")
            );
        }
        assert_eq!(
            failure(&output("", "")),
            "Update command exited with code 1."
        );
    }

    #[test]
    fn only_the_owner_of_a_program_updates_it() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let name = if cfg!(windows) {
            "claude.exe"
        } else {
            "claude"
        };
        let native = if cfg!(windows) {
            ".local/bin"
        } else {
            ".local/share/claude/versions/2.1.0"
        };
        let folder = |path: &str| {
            let folder = root.path().join(path);
            std::fs::create_dir_all(&folder).unwrap();
            crate::process::write_empty_program(&folder.join(name));
            folder
        };
        let env = |folder: &Path| {
            let user = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            Env::from([
                (user.to_owned(), home.to_string_lossy().into_owned()),
                ("PATH".to_owned(), folder.to_string_lossy().into_owned()),
            ])
        };
        let own = plan(
            Driver::Claude,
            "claude",
            &env(&folder(&format!("home/{native}"))),
        );
        assert_eq!(own.update.unwrap().arguments, ["update"]);
        assert_eq!((own.npm, own.channel), (None, Some("latest")));
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let chosen = r#"{ "autoUpdatesChannel": "stable" }"#;
        std::fs::write(home.join(".claude/settings.json"), chosen).unwrap();
        let own = plan(
            Driver::Claude,
            "claude",
            &env(&folder(&format!("home/{native}"))),
        );
        assert_eq!(own.channel, Some("stable"));
        let other = plan(Driver::Claude, "claude", &env(&folder("tools")));
        assert_eq!((other.update, other.manual), (None, None));
        assert!(other.path.is_some());
        assert_eq!(
            plan(Driver::Claude, "claude", &env(root.path())),
            Plan::default()
        );

        let global = if cfg!(windows) {
            "npm/node_modules"
        } else {
            "npm/lib/node_modules"
        };
        let package = root.path().join(global).join("@anthropic-ai/claude-code");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("package.json"), "{}").unwrap();
        crate::process::write_empty_program(&package.join(name));
        let path = if cfg!(windows) {
            folder("npm")
        } else {
            package
        };
        let npm = plan(Driver::Claude, "claude", &env(&path));
        assert!(npm.npm.unwrap().ends_with("npm"));
        assert!(
            npm.update
                .unwrap()
                .shown()
                .ends_with("@anthropic-ai/claude-code@latest")
        );
    }
}
