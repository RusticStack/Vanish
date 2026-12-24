//! What the client lets the agent do without asking.

use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// More paths than this make a change unknown instead of resolving each one.
const MAX_CHANGED_PATHS: usize = 256;

/// How much the user trusts the session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimeMode {
    #[default]
    ApprovalRequired,
    AutoAcceptEdits,
    Auto,
    FullAccess,
}

/// Whether the user is asked before something with effects happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalPolicy {
    Never,
    #[serde(other)]
    Ask,
}

/// What the sandbox permits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Sandbox {
    ReadOnly,
    WorkspaceWrite {
        #[serde(default)]
        writable_roots: Vec<PathBuf>,
    },
    DangerFullAccess,
    ExternalSandbox,
}

/// The rules of one turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuntimePolicy {
    pub runtime_mode: RuntimeMode,
    pub approval_policy: Option<ApprovalPolicy>,
    #[serde(rename = "sandboxPolicy")]
    pub sandbox: Option<Sandbox>,
    pub cwd: Option<PathBuf>,
    /// The thread's other folders; they count like `cwd`.
    pub extra_roots: Vec<PathBuf>,
    /// See [`crate::Launch::own_files`].
    pub own_files: Option<PathBuf>,
}

/// Answer to a permission request before the user is involved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Disposition {
    Allow,
    Ask,
    Deny,
}

/// The files a tool call changes, each exactly as the agent sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangedPaths {
    Known(Vec<String>),
    /// Some part of the change could not be read, so no folder check can approve it.
    Unknown,
}

impl Default for ChangedPaths {
    fn default() -> Self {
        Self::Known(Vec::new())
    }
}

impl ChangedPaths {
    /// Both sets together; unknown stays unknown.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Known(mut left), Self::Known(right)) => {
                for path in right {
                    if !left.contains(&path) {
                        left.push(path);
                    }
                }
                if left.len() > MAX_CHANGED_PATHS {
                    Self::Unknown
                } else {
                    Self::Known(left)
                }
            }
            _ => Self::Unknown,
        }
    }

    /// Reads a tool call's locations, diffs and the path keys of its raw input.
    #[must_use]
    pub fn of_tool_call(tool_call: &Value) -> Self {
        let mut paths = Vec::<String>::new();
        let mut complete = true;
        let mut require = |value: Option<&Value>| match value.and_then(checkable_path) {
            Some(path) => {
                if !paths.iter().any(|known| known == path) {
                    paths.push(path.to_owned());
                }
            }
            None => complete = false,
        };
        let mut readable = true;
        match tool_call.get("locations") {
            Some(Value::Array(locations)) => {
                for location in locations {
                    require(location.get("path"));
                }
            }
            None | Some(Value::Null) => {}
            Some(_) => readable = false,
        }
        match tool_call.get("content") {
            Some(Value::Array(entries)) => {
                for entry in entries {
                    match entry.get("type").and_then(Value::as_str) {
                        Some("content" | "terminal") => {}
                        Some("diff") => match entry.get("changes") {
                            None | Some(Value::Null) => require(entry.get("path")),
                            Some(Value::Array(changes)) => {
                                if let Some(path) = present(entry.get("path")) {
                                    require(Some(path));
                                }
                                for change in changes {
                                    match change.get("operation").and_then(Value::as_str) {
                                        Some("move") => {
                                            require(change.get("oldPath"));
                                            require(change.get("path"));
                                        }
                                        // A copy only reads its source.
                                        Some("add" | "delete" | "modify" | "copy") => {
                                            require(change.get("path"));
                                        }
                                        _ => readable = false,
                                    }
                                }
                            }
                            Some(_) => readable = false,
                        },
                        _ => readable = false,
                    }
                }
            }
            None | Some(Value::Null) => {}
            Some(_) => readable = false,
        }
        if let Some(input) = tool_call.get("rawInput").and_then(Value::as_object) {
            for key in ["path", "filePath", "file_path"] {
                if let Some(value) = present(input.get(key)) {
                    require(Some(value));
                }
            }
        }
        if complete && readable && paths.len() <= MAX_CHANGED_PATHS {
            Self::Known(paths)
        } else {
            Self::Unknown
        }
    }
}

fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null())
}

/// The path when policy can resolve it the way the agent will.
fn checkable_path(value: &Value) -> Option<&str> {
    let value = value.as_str()?;
    if value.trim().is_empty() || value.contains('\0') {
        return None;
    }
    // Windows resolves `\x` and `/x` from the drive root, not from the working directory.
    if Path::new(value).has_root() {
        return Some(value);
    }
    // `~`, a URL scheme or a drive prefix may mean another file to the agent.
    if value.starts_with('~') || has_scheme(value) || (cfg!(unix) && value.contains('\\')) {
        return None;
    }
    Some(value)
}

fn has_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// The absolute form of `path`, joined to `cwd` exactly as written.
fn absolute(path: &Path, cwd: Option<&Path>) -> Option<PathBuf> {
    if path.as_os_str().to_string_lossy().trim().is_empty() {
        return None;
    }
    if path.has_root() {
        return Some(path.to_path_buf());
    }
    let cwd = cwd?;
    if cwd.as_os_str().is_empty() {
        return None;
    }
    let mut joined = OsString::from(cwd);
    if !joined
        .to_string_lossy()
        .ends_with(std::path::MAIN_SEPARATOR)
    {
        joined.push(std::path::MAIN_SEPARATOR_STR);
    }
    joined.push(path);
    Some(PathBuf::from(joined))
}

/// Resolves symlinks of the deepest existing ancestor, so a new file below a link is judged by
/// where it would really be written. `None` for anything that cannot be decided.
pub(crate) fn canonical_for_containment(path: &Path) -> Option<PathBuf> {
    let mut candidate = path.to_path_buf();
    let mut missing: Vec<OsString> = Vec::new();
    loop {
        match dunce::canonicalize(&candidate) {
            Ok(mut real) => {
                for part in missing.iter().rev() {
                    match Path::new(part).components().next() {
                        Some(Component::ParentDir) => {
                            real.pop();
                        }
                        Some(Component::CurDir) | None => {}
                        Some(_) => real.push(part),
                    }
                }
                return Some(real);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        // A dangling link exists even though its target does not.
        match std::fs::symlink_metadata(&candidate) {
            Ok(_) => return None,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        let mut components = candidate.components();
        let last = components.next_back()?;
        missing.push(last.as_os_str().to_owned());
        let parent = components.as_path().to_path_buf();
        if parent.as_os_str().is_empty() {
            return None;
        }
        candidate = parent;
    }
}

pub(crate) fn is_within(path: &Path, root: &Path) -> bool {
    let mut parts = path.components();
    root.components().all(|expected| {
        parts.next().is_some_and(|actual| {
            if cfg!(windows) {
                actual.as_os_str().to_string_lossy().to_lowercase()
                    == expected.as_os_str().to_string_lossy().to_lowercase()
            } else {
                actual == expected
            }
        })
    }) && parts.all(|part| part != Component::ParentDir)
}

impl RuntimePolicy {
    fn requires_approval(&self) -> bool {
        match self.approval_policy {
            None => self.runtime_mode == RuntimeMode::ApprovalRequired,
            Some(policy) => policy != ApprovalPolicy::Never,
        }
    }

    /// `cwd` as an absolute folder.
    fn folder(&self) -> Option<PathBuf> {
        self.cwd
            .as_deref()
            .filter(|cwd| !cwd.to_string_lossy().trim().is_empty())
            .and_then(|cwd| absolute(cwd, std::env::current_dir().ok().as_deref()))
    }

    fn keeps_in_workspace(&self, writable_roots: &[PathBuf], changed: &ChangedPaths) -> bool {
        let cwd = self.folder();
        let roots = cwd.iter().chain(writable_roots).chain(&self.extra_roots);
        self.keeps_in(roots, changed)
    }

    pub(crate) fn keeps_to_own_files(&self, changed: &ChangedPaths) -> bool {
        self.keeps_in(&self.own_files, changed)
    }

    fn keeps_in<'a>(
        &self,
        roots: impl IntoIterator<Item = &'a PathBuf>,
        changed: &ChangedPaths,
    ) -> bool {
        let ChangedPaths::Known(changed) = changed else {
            return false;
        };
        if changed.is_empty() {
            return false;
        }
        let cwd = self.folder();
        let cwd = cwd.as_deref();
        let roots: Vec<PathBuf> = roots
            .into_iter()
            .filter_map(|root| canonical_for_containment(&absolute(root, cwd)?))
            .collect();
        changed.iter().all(|path| {
            absolute(Path::new(path), cwd)
                .and_then(|path| canonical_for_containment(&path))
                .is_some_and(|path| roots.iter().any(|root| is_within(&path, root)))
        })
    }

    /// Whether some change is not the agent's to decide, so that it has to ask first.
    #[must_use]
    pub fn holds_back(&self) -> bool {
        self.disposition(Some("execute"), &ChangedPaths::Unknown) != Disposition::Allow
    }

    /// The answer for a tool of ACP kind `kind` that changes `changed`.
    #[must_use]
    pub fn disposition(&self, kind: Option<&str>, changed: &ChangedPaths) -> Disposition {
        let kind = kind.unwrap_or("other");
        if matches!(kind, "read" | "search" | "think") {
            return Disposition::Allow;
        }
        if self.requires_approval() {
            return Disposition::Ask;
        }
        let mutation = matches!(kind, "edit" | "delete" | "move");
        match &self.sandbox {
            Some(Sandbox::ReadOnly) => Disposition::Deny,
            Some(Sandbox::WorkspaceWrite { writable_roots }) => {
                if mutation && self.keeps_in_workspace(writable_roots, changed) {
                    Disposition::Allow
                } else {
                    Disposition::Deny
                }
            }
            Some(Sandbox::DangerFullAccess | Sandbox::ExternalSandbox) => Disposition::Allow,
            None => match self.runtime_mode {
                RuntimeMode::ApprovalRequired => Disposition::Deny,
                // Auto-accept covers file changes in the thread's own folders.
                RuntimeMode::AutoAcceptEdits if self.approval_policy.is_none() => {
                    if mutation && self.keeps_in_workspace(&[], changed) {
                        Disposition::Allow
                    } else {
                        Disposition::Ask
                    }
                }
                _ => Disposition::Allow,
            },
        }
    }
}
