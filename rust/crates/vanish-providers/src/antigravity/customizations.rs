//! The user's instructions, rules and skills for all projects, in an account with a folder of its
//! own. `agy` looks for them in the account's folder only, so files there name the user's, in the
//! two ways Google documents: a rule file includes another with `@[label](path)`, and a discovery
//! manifest lists folders and further manifests. Nothing is copied or linked, and what the user
//! changes counts from the next message on.

use std::io;
use std::path::Path;

use serde_json::json;
use vanish_settings::files::write_atomic;

/// Files in the account's folder, and what each names in the user's home.
const FILES: [(&str, &[&str]); 6] = [
    ("AGENTS.md", &[".gemini/AGENTS.md"]),
    ("GEMINI.md", &[".gemini/GEMINI.md"]),
    ("config/AGENTS.md", &[".gemini/config/AGENTS.md"]),
    ("config/GEMINI.md", &[".gemini/config/GEMINI.md"]),
    (
        "config/rules.json",
        &[".gemini/config/rules.json", ".gemini/config/rules"],
    ),
    (
        "config/skills.json",
        &[
            ".gemini/config/skills.json",
            ".gemini/config/skills",
            ".gemini/antigravity-cli/skills",
            ".gemini/skills",
            ".agents/skills",
        ],
    ),
];

fn naming(file: &str, places: &[&str]) -> String {
    if file.ends_with(".md") {
        let include = |place| format!("@[{place}](~/{place})\n");
        return places.iter().map(include).collect();
    }
    let paths = |manifests: bool| {
        let places = places.iter().filter(|p| p.ends_with(".json") == manifests);
        let paths = places.map(|place| json!({ "path": format!("~/{place}") }));
        paths.collect::<Vec<_>>()
    };
    format!(
        "{}\n",
        json!({ "inherits": paths(true), "entries": paths(false) })
    )
}

/// Whether the file is as this app writes it for any of the places. `agy` adds what it learned to
/// such files, and then they are not ours to change.
fn is_ours(text: &str, file: &str, places: &[&str]) -> bool {
    (0..1_u32 << places.len()).any(|set| {
        let some = (0..).zip(places).filter(|(at, _)| set >> at & 1 == 1);
        let some: Vec<&str> = some.map(|(_, place)| *place).collect();
        text == naming(file, &some)
    })
}

/// Makes the account name what the user has now.
pub(super) fn name_users_files(home: &Path, account: &Path) -> io::Result<()> {
    for (file, places) in FILES {
        let path = account.join(file);
        let there: Vec<&str> = places
            .iter()
            .copied()
            .filter(|place| home.join(place).exists())
            .collect();
        let wanted = (!there.is_empty()).then(|| naming(file, &there));
        let found = match std::fs::read_to_string(&path) {
            Ok(found) => Some(found),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        if found == wanted || found.is_some_and(|found| !is_ours(&found, file, places)) {
            continue;
        }
        match wanted {
            Some(wanted) => {
                std::fs::create_dir_all(path.parent().unwrap_or(account))?;
                write_atomic(&path, wanted.as_bytes())?;
            }
            None => std::fs::remove_file(&path)?,
        }
    }
    Ok(())
}
