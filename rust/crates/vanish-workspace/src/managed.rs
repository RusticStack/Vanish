//! Folders the server makes itself: those of threads without a project, and new projects.
//! Everything here blocks.

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use unicode_normalization::UnicodeNormalization;
use vanish_contracts::{ProjectId, ProjectScript, ThreadId};

use crate::git::{Git, GitRequest};
use crate::paths;

const NAMED_ATTEMPTS: u32 = 100;
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, thiserror::Error)]
pub enum ManagedError {
    #[error("Threads without a project are not available on this environment.")]
    Unavailable,
    #[error(
        "Threads without a project are off because the Vanish home {base_dir} is inside the Git repository {repository}. If that repository was created by mistake, move {repository}/.git out of the way; otherwise point VANISH_HOME (or --base-dir) at a folder outside it. Then restart Vanish."
    )]
    InRepository {
        base_dir: String,
        repository: String,
    },
    #[error("Failed to create the folder for threads without a project.")]
    ScratchFolder { cause: String },
    #[error("Failed to create the project for threads without a project.")]
    ScratchProject { cause: String },
    #[error("Git isn't installed on this machine. Install Git to create a project.")]
    GitMissing,
    #[error("Failed to create the project folder.")]
    NamedFolder { cause: String },
    #[error("Failed to create the project.")]
    NamedProject { cause: String },
}

#[derive(Debug, Clone)]
pub struct CreateFailure {
    /// Another project already owns the folder.
    pub conflict: bool,
    pub detail: String,
}

/// What these folders need of the server's projects.
pub trait ProjectHost: Send + Sync {
    /// The project whose folder is `root`, deleted ones included.
    fn project_at(&self, root: &str) -> Result<Option<ProjectId>, String>;
    fn workspace_root(&self, project: &ProjectId) -> Result<Option<String>, String>;
    /// The one project titled "No project" at `root`, made if absent. A new one gets the
    /// lucide icon `message-square-dashed` in gray.
    fn scratch_project(&self, root: &str) -> Result<ProjectId, String>;
    fn create_project(
        &self,
        title: &str,
        root: &str,
        scripts: Option<&[ProjectScript]>,
    ) -> Result<ProjectId, CreateFailure>;
    /// `git commit --message "Initial commit"` in `folder`; the error is its stderr.
    fn initial_commit(&self, folder: &str) -> Result<(), String>;
}

#[derive(Debug)]
pub struct NamedProject {
    pub project_id: ProjectId,
    pub workspace_root: String,
    pub commit_error: Option<String>,
}

pub struct ManagedFolders {
    git: Arc<dyn Git>,
    host: Arc<dyn ProjectHost>,
    base_dir: String,
    /// The repository holding the base folder, once Git has answered.
    probed: OnceLock<Option<String>>,
}

/// Where threads without a project keep their folders, whether or not they are allowed.
#[must_use]
pub fn scratch_folder_root(base_dir: &str) -> String {
    paths::resolve(base_dir, "scratch")
}

fn latin_fold(letter: char) -> Option<&'static str> {
    Some(match letter {
        'Ŀ' => "L",
        'ŀ' => "l",
        'ŉ' => "n",
        'Đ' | 'Ð' => "D",
        'đ' | 'ð' => "d",
        'ß' => "ss",
        'ẞ' => "SS",
        'Ł' => "L",
        'ł' => "l",
        'Ø' => "O",
        'ø' => "o",
        'Æ' => "AE",
        'æ' => "ae",
        'Œ' => "OE",
        'œ' => "oe",
        'Þ' => "TH",
        'þ' => "th",
        'Ħ' => "H",
        'ħ' => "h",
        'ı' => "i",
        'ĸ' => "q",
        'Ŋ' => "N",
        'ŋ' => "n",
        'Ŧ' => "T",
        'ŧ' => "t",
        _ => return None,
    })
}

/// Lowercase ASCII words of `text`, accented Latin letters folded.
fn words(text: &str) -> Vec<String> {
    let mut folded = String::with_capacity(text.len());
    for letter in text.chars() {
        match latin_fold(letter) {
            Some(plain) => folded.push_str(plain),
            None => folded.push(letter),
        }
    }
    folded
        .nfkd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect::<String>()
        .to_lowercase()
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn clipped(mut slug: String, most: usize) -> String {
    slug.truncate(most);
    slug.trim_end_matches('-').to_owned()
}

fn project_folder_name(name: &str) -> String {
    let slug = clipped(words(name).join("-"), 64);
    // Windows refuses these as names.
    let reserved = matches!(slug.as_str(), "con" | "prn" | "aux" | "nul")
        || (slug.len() == 4
            && (slug.starts_with("com") || slug.starts_with("lpt"))
            && matches!(slug.as_bytes()[3], b'1'..=b'9'));
    match slug.as_str() {
        "" => "project".to_owned(),
        _ if reserved => format!("{slug}-project"),
        _ => slug,
    }
}

/// The UTC date as `yyyy-mm-dd`.
fn date(now: SystemTime) -> String {
    let days = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs() / 86_400);
    // Howard Hinnant's `civil_from_days`, for dates from 1970 on.
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

const ICON_BACKGROUNDS: [&str; 15] = [
    "#dc2626", "#ea580c", "#d97706", "#16a34a", "#059669", "#0d9488", "#0891b2", "#0284c7",
    "#2563eb", "#4f46e5", "#7c3aed", "#9333ea", "#c026d3", "#db2777", "#e11d48",
];

fn icon_svg(name: &str) -> String {
    let mut initials = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(2)
        .filter_map(|word| word.chars().next())
        .collect::<String>()
        .to_uppercase();
    if initials.is_empty() {
        initials = name.trim().chars().next().unwrap_or('?').to_string();
    }
    let hash = name.chars().fold(0_u32, |hash, c| {
        hash.wrapping_mul(31).wrapping_add(u32::from(c))
    });
    let background = ICON_BACKGROUNDS[hash as usize % ICON_BACKGROUNDS.len()];
    let size = if initials.encode_utf16().count() > 1 {
        26
    } else {
        32
    };
    let text = initials
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    [
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">"#.to_owned(),
        format!(r#"  <rect width="64" height="64" rx="14" fill="{background}"/>"#),
        format!(r##"  <text x="32" y="32" dy="0.35em" text-anchor="middle" font-family="ui-sans-serif, system-ui, -apple-system, sans-serif" font-size="{size}" font-weight="600" fill="#ffffff">{text}</text>"##),
        "</svg>".to_owned(),
        String::new(),
    ]
    .join("\n")
}

fn readme(name: &str) -> String {
    format!(
        "<img src=\"assets/icon.svg\" width=\"64\" height=\"64\" alt=\"\">\n\n# {name}\n\nCreated in Vanish.\n"
    )
}

fn describe_commit_failure(stderr: &str) -> String {
    let lower = stderr.to_lowercase();
    if [
        "identity unknown",
        "tell me who you are",
        "no name was given",
        "no email was given",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return "Git has no name or email on this machine. Set user.name and user.email, then commit.".to_owned();
    }
    stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("Git could not make the first commit.")
        .to_owned()
}

/// Makes the first free folder of `names`. Making it claims it, so racers move on.
fn claim(names: impl Iterator<Item = String>) -> io::Result<Option<String>> {
    for folder in names {
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(Some(folder)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

impl ManagedFolders {
    #[must_use]
    pub fn new(git: Arc<dyn Git>, host: Arc<dyn ProjectHost>, base_dir: String) -> Self {
        Self {
            git,
            host,
            base_dir,
            probed: OnceLock::new(),
        }
    }

    fn git(&self, cwd: &str, args: &[&str]) -> io::Result<(i32, String)> {
        let args: Vec<String> = args.iter().map(|&a| a.to_owned()).collect();
        let mut out = Vec::new();
        let request = GitRequest {
            cwd: Path::new(cwd),
            args: &args,
            stdin: b"",
            timeout: GIT_TIMEOUT,
        };
        let code = self.git.run(&request, &mut |chunk| {
            if out.len() < 64 * 1024 {
                out.extend_from_slice(chunk);
            }
        })?;
        Ok((code, String::from_utf8_lossy(&out).trim().to_owned()))
    }

    /// The scratch folder's root. A checkout around it would give scratch folders its Git
    /// status and checkpoints, so the base folder must be outside every work tree.
    fn scratch_probe(&self) -> Result<String, ManagedError> {
        let repository = match self.probed.get() {
            Some(known) => known.clone(),
            None => {
                let found = match self.git(&self.base_dir, &["rev-parse", "--show-toplevel"]) {
                    Ok((0, root)) => Some(root),
                    Ok(_) => None,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    // A timeout is not an answer: ask again next time.
                    Err(_) => return Err(ManagedError::Unavailable),
                };
                if let Some(repository) = &found {
                    tracing::warn!(repository, "threads without a project are off");
                }
                self.probed.get_or_init(|| found).clone()
            }
        };
        match repository {
            Some(repository) => Err(ManagedError::InRepository {
                base_dir: self.base_dir.clone(),
                repository,
            }),
            None => Ok(scratch_folder_root(&self.base_dir)),
        }
    }

    /// A linked scratch folder lets the project live at either the link or its target.
    fn scratch_project_root(&self, root: String) -> String {
        match paths::real_path(&root) {
            Ok(target)
                if target != root && matches!(self.host.project_at(&target), Ok(Some(_))) =>
            {
                target
            }
            _ => root,
        }
    }

    /// Whether Git has answered, so that [`scratch_root`](Self::scratch_root) stays as it is.
    #[must_use]
    pub fn is_scratch_known(&self) -> bool {
        self.probed.get().is_some()
    }

    /// `None` while threads without a project are off or Git has not answered.
    #[must_use]
    pub fn scratch_root(&self) -> Option<String> {
        self.scratch_probe()
            .ok()
            .map(|root| self.scratch_project_root(root))
    }

    pub fn ensure_scratch_project(&self) -> Result<ProjectId, ManagedError> {
        let probed = self.scratch_probe()?;
        fs::create_dir_all(&probed).map_err(|e| ManagedError::ScratchFolder {
            cause: e.to_string(),
        })?;
        self.host
            .scratch_project(&self.scratch_project_root(probed))
            .map_err(|cause| ManagedError::ScratchProject { cause })
    }

    #[must_use]
    pub fn is_scratch_project(&self, project: &ProjectId) -> bool {
        self.scratch_root()
            .is_some_and(|root| self.is_at(project, &root))
    }

    fn is_at(&self, project: &ProjectId, root: &str) -> bool {
        let folder = self.host.workspace_root(project).ok().flatten();
        folder.is_some_and(|folder| paths::absolute(&folder).ok() == paths::absolute(root).ok())
    }

    /// A new folder for a thread of the scratch project, named from its first message.
    /// `None` for threads of other projects.
    pub fn folder_for_thread(
        &self,
        project: &ProjectId,
        thread: &ThreadId,
        text: &str,
    ) -> Result<Option<String>, ManagedError> {
        let Some(root) = self.scratch_root().filter(|root| self.is_at(project, root)) else {
            return Ok(None);
        };
        let slug = clipped(
            words(text)
                .into_iter()
                .take(5)
                .collect::<Vec<_>>()
                .join("-"),
            48,
        );
        let id: String = thread
            .as_str()
            .to_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let date = date(SystemTime::now());
        let folder = |id: &str| {
            let parts: Vec<&str> = [date.as_str(), slug.as_str(), id]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect();
            paths::join(&root, &parts.join("-"))
        };
        let cannot = |e: io::Error| ManagedError::ScratchFolder {
            cause: e.to_string(),
        };
        fs::create_dir_all(&root).map_err(cannot)?;
        let full = folder(&id);
        let short = folder(&id[id.len().saturating_sub(8)..]);
        // Only has to differ from the names taken before it.
        let random = std::iter::repeat_with(|| {
            let number = RandomState::new().build_hasher().finish();
            format!("{full}-{:08x}", number >> 32)
        })
        .take(8);
        claim([short, full.clone()].into_iter().chain(random)).map_err(cannot)
    }

    /// Where new projects are made.
    #[must_use]
    pub fn named_projects_root(&self) -> String {
        paths::resolve(&self.base_dir, "projects")
    }

    fn scaffold(&self, folder: &str, name: &str) -> Result<Option<String>, ManagedError> {
        let git = |args: &[&str]| match self.git(folder, args) {
            Ok((0, _)) => Ok(()),
            Ok((code, _)) => Err(ManagedError::NamedFolder {
                cause: format!("git exited with {code}"),
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(ManagedError::GitMissing),
            Err(error) => Err(ManagedError::NamedFolder {
                cause: error.to_string(),
            }),
        };
        let branch = match self.git(folder, &["config", "--get", "init.defaultBranch"]) {
            Ok((0, branch)) if !branch.is_empty() => branch,
            _ => "main".to_owned(),
        };
        git(&["init", &format!("--initial-branch={branch}")])?;
        let cannot = |e: io::Error| ManagedError::NamedFolder {
            cause: e.to_string(),
        };
        let at = |name: &str| paths::join(folder, name);
        fs::write(at("README.md"), readme(name)).map_err(cannot)?;
        fs::create_dir(at("assets")).map_err(cannot)?;
        fs::write(paths::join(&at("assets"), "icon.svg"), icon_svg(name)).map_err(cannot)?;
        // Named files and forced, so ignore rules cannot drop them; `core.safecrlf` would
        // refuse LF files under CRLF conversion.
        git(&[
            "-c",
            "core.safecrlf=false",
            "add",
            "--force",
            "--",
            "README.md",
            "assets/icon.svg",
        ])?;
        Ok(self
            .host
            .initial_commit(folder)
            .err()
            .map(|stderr| describe_commit_failure(&stderr)))
    }

    /// A new project as a committed repository. A failed creation removes its folder unless
    /// a project owns it.
    pub fn create_named_project(
        &self,
        name: &str,
        scripts: Option<&[ProjectScript]>,
    ) -> Result<NamedProject, ManagedError> {
        let root = self.named_projects_root();
        let cannot = |cause: String| ManagedError::NamedFolder { cause };
        fs::create_dir_all(&root).map_err(|e| cannot(e.to_string()))?;
        let slug = project_folder_name(name);
        let names = (1..=NAMED_ATTEMPTS).map(|attempt| {
            if attempt == 1 {
                paths::join(&root, &slug)
            } else {
                paths::join(&root, &format!("{slug}-{attempt}"))
            }
        });
        let folder = claim(names)
            .map_err(|e| cannot(e.to_string()))?
            .ok_or_else(|| cannot(format!("Every folder name for \"{slug}\" is taken.")))?;
        let remove = |folder: &str| {
            if let Err(error) = fs::remove_dir_all(folder) {
                tracing::warn!(%error, folder, "could not remove an unused project folder");
            }
        };
        let commit_error = self
            .scaffold(&folder, name)
            .inspect_err(|_| remove(&folder))?;
        match self.host.create_project(name, &folder, scripts) {
            Ok(project_id) => Ok(NamedProject {
                project_id,
                workspace_root: folder,
                commit_error,
            }),
            Err(failure) => {
                if !failure.conflict && matches!(self.host.project_at(&folder), Ok(None)) {
                    remove(&folder);
                }
                Err(ManagedError::NamedProject {
                    cause: failure.detail,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_ascii_words() {
        assert_eq!(project_folder_name("  Zoë's Łódź app! "), "zoe-s-lodz-app");
        assert_eq!(project_folder_name("COM1"), "com1-project");
        assert_eq!(project_folder_name("日本"), "project");
        assert_eq!(
            date(UNIX_EPOCH + Duration::from_secs(1_798_761_599)),
            "2026-12-31"
        );
    }
}
