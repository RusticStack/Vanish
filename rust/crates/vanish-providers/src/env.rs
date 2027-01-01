//! The environment a provider's program is started with.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use vanish_contracts::ProviderInstanceEnvironmentVariable;

pub type Env = BTreeMap<String, String>;

/// This process's environment, as far as it is text.
#[must_use]
pub fn inherited() -> Env {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// Looks a variable up; Windows ignores the case of names.
#[must_use]
pub fn get<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    if cfg!(windows) {
        env.iter()
            .rfind(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    } else {
        env.get(name).map(String::as_str)
    }
}

/// Sets a variable and removes its other spellings.
pub(crate) fn set(env: &mut Env, name: &str, value: Option<String>) {
    let name = if cfg!(windows) {
        env.retain(|key, _| !key.eq_ignore_ascii_case(name));
        name.to_uppercase()
    } else {
        env.remove(name);
        name.to_owned()
    };
    if let Some(value) = value {
        env.insert(name, value);
    }
}

/// The user's home folder as programs started with `env` see it.
#[must_use]
pub fn home(env: &Env) -> PathBuf {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    get(env, name)
        .filter(|home| !home.trim().is_empty())
        .map_or_else(PathBuf::new, PathBuf::from)
}

/// Expands a leading `~`; a program started by us gets no shell to do it.
#[must_use]
pub fn expand_home(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) if rest.starts_with(['/', '\\']) => home.join(&rest[1..]),
        _ => PathBuf::from(path),
    }
}

/// The variables of an instance laid over the inherited ones.
#[must_use]
pub fn for_instance(base: &Env, variables: &[ProviderInstanceEnvironmentVariable]) -> Env {
    let mut env = base.clone();
    let home = home(base);
    for variable in variables {
        let value = match variable.name.as_str() {
            "CODEX_HOME" | "CLAUDE_CONFIG_DIR" => expand_home(&variable.value, &home)
                .to_string_lossy()
                .into_owned(),
            _ => variable.value.clone(),
        };
        set(&mut env, &variable.name, Some(value));
    }
    env
}

/// An agent's commands have no one to answer them. On Windows git would even wait for a password in
/// a console without a window. `EDITOR` and `PAGER` count least for git, so what the user set in
/// its configuration stays.
pub(crate) fn never_ask(env: &mut Env) {
    let defaults: [(&str, &str, &[&str]); 3] = [
        ("GIT_TERMINAL_PROMPT", "0", &["GIT_TERMINAL_PROMPT"]),
        ("PAGER", "cat", &["PAGER"]),
        // It leaves the text as it is and succeeds.
        ("EDITOR", "true", &["EDITOR", "VISUAL"]),
    ];
    for (name, value, own) in defaults {
        if own.iter().all(|own| get(env, own).is_none()) {
            set(env, name, Some(value.to_owned()));
        }
    }
}

/// The folders the vendors' install scripts and the package managers put programs in.
#[must_use]
pub fn vendor_folders(env: &Env) -> Vec<PathBuf> {
    let home = home(env);
    let data = |name, usual| {
        get(env, name)
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .map_or_else(|| home.join(usual), PathBuf::from)
    };
    let grok = data("GROK_HOME", ".grok").join("bin");
    if !cfg!(windows) {
        return vec![home.join(".local/bin"), grok];
    }
    let local = data("LOCALAPPDATA", r"AppData\Local");
    let roaming = data("APPDATA", r"AppData\Roaming");
    vec![
        home.join(r".local\bin"),
        local.join(r"Programs\OpenAI\Codex\bin"),
        local.join(r"agy\bin"),
        local.join(r"devin\cli\bin"),
        grok,
        roaming.join("npm"),
        local.join(r"Programs\nodejs"),
        local.join(r"Volta\bin"),
        local.join("pnpm"),
        home.join(r".bun\bin"),
        home.join(r"scoop\shims"),
    ]
}

/// Adds the vendors' folders after the user's own `PATH`, so that a program installed a moment
/// ago is found without a restart and never hides the user's copy.
pub fn add_vendor_folders(env: &mut Env) {
    let folders = vendor_folders(env);
    add_folders(env, folders);
}

/// Adds folders at the end of `PATH`, those it does not have yet.
pub fn add_folders(env: &mut Env, folders: impl IntoIterator<Item = PathBuf>) {
    let Some(path) = get(env, "PATH").map(str::to_owned) else {
        return;
    };
    let normal = |folder: &Path| {
        let text = folder.to_string_lossy();
        let text = text.trim_end_matches(['/', '\\']);
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text.to_owned()
        }
    };
    let mut present: Vec<String> = std::env::split_paths(&path)
        .map(|folder| normal(&folder))
        .collect();
    let separator = if cfg!(windows) { ";" } else { ":" };
    let mut extended = path;
    for folder in folders {
        let name = normal(&folder);
        if !name.is_empty() && !present.contains(&name) {
            extended.push_str(separator);
            extended.push_str(&folder.to_string_lossy());
            present.push(name);
        }
    }
    set(env, "PATH", Some(extended));
}

/// For checks in the background: a mise shim would otherwise download a missing program.
pub(crate) fn for_probe(env: &Env) -> Env {
    let mut env = env.clone();
    env.insert("MISE_OFFLINE".to_owned(), "1".to_owned());
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str, value: &str) -> ProviderInstanceEnvironmentVariable {
        ProviderInstanceEnvironmentVariable {
            name: name.to_owned(),
            value: value.to_owned(),
            sensitive: false,
            value_redacted: None,
        }
    }

    fn base() -> Env {
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        Env::from([
            (home.to_owned(), "/home/user".to_owned()),
            ("PATH".to_owned(), "/bin".to_owned()),
        ])
    }

    #[test]
    fn own_variables_win_and_homes_are_expanded() {
        let env = for_instance(
            &base(),
            &[text("CODEX_HOME", "~/work"), text("PATH", "/own")],
        );
        assert_eq!(
            PathBuf::from(&env["CODEX_HOME"]),
            Path::new("/home/user").join("work")
        );
        assert_eq!(get(&env, "PATH"), Some("/own"));
    }

    #[test]
    fn commands_ask_nothing_unless_the_user_chose_so() {
        let mut env = base();
        never_ask(&mut env);
        let asks = ["GIT_TERMINAL_PROMPT", "PAGER", "EDITOR"].map(|name| get(&env, name));
        assert_eq!(asks, [Some("0"), Some("cat"), Some("true")]);

        let own = [text("PAGER", "less"), text("VISUAL", "code --wait")];
        let mut env = for_instance(&base(), &own);
        never_ask(&mut env);
        assert_eq!(get(&env, "PAGER"), Some("less"));
        assert_eq!(get(&env, "EDITOR"), None);
    }

    #[test]
    fn checks_get_more_time_but_never_less() {
        use std::time::Duration;
        let limit = |value: &str| {
            let env = Env::from([("VANISH_CODEX_PROBE_TIMEOUT_MS".to_owned(), value.to_owned())]);
            crate::process::limit("CODEX", Duration::from_secs(20), &env).as_secs()
        };
        assert_eq!(["60000", "5000", "-1", "soon"].map(limit), [60, 20, 20, 20]);
    }

    #[test]
    fn vendor_folders_come_last_and_once() {
        let mut env = base();
        add_vendor_folders(&mut env);
        let once = env.clone();
        add_vendor_folders(&mut env);
        assert_eq!(env, once);
        assert!(env["PATH"].starts_with("/bin"));
        assert!(env["PATH"].len() > "/bin".len());
    }
}
