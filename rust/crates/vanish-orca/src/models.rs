//! The vendor's model names as the ids Vanish offers.

use std::collections::HashMap;

use crate::types::Provider;

const LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// The models that can be chosen.
#[derive(Debug, Clone, Default)]
pub struct Models(HashMap<(Provider, String), String>);

impl Models {
    /// A model a program listed itself, such as what `agy` offers or a user's own.
    pub fn add(&mut self, provider: Provider, id: &str) {
        self.0.insert((provider, id.to_lowercase()), id.to_owned());
    }

    fn get(&self, provider: Provider, name: &str) -> Option<&String> {
        self.0.get(&(provider, name.to_lowercase()))
    }

    /// The id of a model a transcript names, and the reasoning level when the name carries one.
    /// `None` for a model that cannot be chosen.
    pub(crate) fn resolve(
        &self,
        provider: Provider,
        name: &str,
    ) -> Option<(String, Option<String>)> {
        let mut name = name.trim();
        if provider == Provider::Claude {
            name = undecorated(name);
        }
        if let Some(id) = self.get(provider, name) {
            return Some((id.clone(), None));
        }
        match provider {
            // `claude-opus-4-5-20251101`
            Provider::Claude => {
                let (base, date) = name.rsplit_once('-')?;
                let dated = date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit());
                Some((self.get(provider, base).filter(|_| dated)?.clone(), None))
            }
            Provider::Codex => None,
            // `gemini-…-high` names a model and how hard it thinks.
            Provider::Antigravity => {
                let (base, level) = name.rsplit_once('-')?;
                let known = LEVELS.contains(&level);
                let id = self.get(provider, base).filter(|_| known)?;
                Some((id.clone(), Some(level.to_owned())))
            }
        }
    }
}

/// Without the context window suffix and what Bedrock and Vertex add to an id.
fn undecorated(name: &str) -> &str {
    let name = name.strip_suffix("[1m]").unwrap_or(name);
    let name = name.split_once("anthropic.").map_or(name, |(_, id)| id);
    let name = name.split_once('@').map_or(name, |(id, _)| id);
    match name.rsplit_once("-v") {
        Some((id, version))
            if version.starts_with(|c: char| c.is_ascii_digit())
                && version.bytes().all(|b| b.is_ascii_digit() || b == b':') =>
        {
            id
        }
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_ids() {
        let mut models = Models::default();
        models.add(Provider::Claude, "claude-opus-4-5");
        models.add(Provider::Codex, "gpt-x");
        models.add(Provider::Antigravity, "gem-x");
        let id = |provider, name| models.resolve(provider, name).map(|(id, _)| id);
        let opus = Some("claude-opus-4-5".to_owned());
        assert_eq!(id(Provider::Claude, "claude-opus-4-5-20251101"), opus);
        assert_eq!(
            id(Provider::Claude, "us.anthropic.claude-opus-4-5-v1:0"),
            opus
        );
        assert_eq!(id(Provider::Claude, "claude-opus-4-5@20251101[1m]"), opus);
        assert_eq!(id(Provider::Claude, "claude-nothing-1"), None);
        assert_eq!(id(Provider::Codex, "gpt-x"), Some("gpt-x".to_owned()));
        assert_eq!(id(Provider::Codex, "gpt-unknown"), None);
        assert_eq!(
            models.resolve(Provider::Antigravity, "gem-x-high"),
            Some(("gem-x".to_owned(), Some("high".to_owned())))
        );
        assert_eq!(id(Provider::Antigravity, "gem-y-high"), None);
    }
}
