//! What fills the context window, as the program itself counts it.

use serde_json::Value;

/// The answer to [`crate::Control::ContextUsage`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContextUsage {
    /// How much the program fills before it compacts, which can be less than the model holds.
    pub window: Option<u64>,
    /// The largest first.
    pub parts: Vec<ContextPart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPart {
    /// The program's own word for it, such as "Memory files".
    pub name: String,
    pub tokens: u64,
    /// The MCP servers or memory files it is made of, the largest first.
    pub items: Vec<(String, u64)>,
}

fn list<'a>(answer: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    answer[name].as_array().into_iter().flatten()
}

fn largest_first(items: &mut [(String, u64)]) {
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
}

/// Only tools that are loaded take room.
fn servers(answer: &Value) -> Vec<(String, u64)> {
    let mut servers: Vec<(String, u64)> = Vec::new();
    for tool in list(answer, "mcpTools").filter(|tool| tool["isLoaded"] != false) {
        let (Some(name), Some(tokens)) = (tool["serverName"].as_str(), tool["tokens"].as_u64())
        else {
            continue;
        };
        match servers.iter_mut().find(|(server, _)| server == name) {
            Some((_, sum)) => *sum += tokens,
            None => servers.push((name.to_owned(), tokens)),
        }
    }
    servers
}

fn files(answer: &Value) -> Vec<(String, u64)> {
    list(answer, "memoryFiles")
        .filter_map(|file| Some((file["path"].as_str()?.to_owned(), file["tokens"].as_u64()?)))
        .collect()
}

impl ContextUsage {
    #[must_use]
    pub fn read(answer: &Value) -> Self {
        let mut parts: Vec<ContextPart> = list(answer, "categories")
            // The others are free, kept free for the summary, or loaded only when needed.
            .filter(|part| part["kind"] == "used")
            .filter_map(|part| {
                let mut items = match part["id"].as_str() {
                    Some("mcp_tools") => servers(answer),
                    Some("memory_files") => files(answer),
                    _ => Vec::new(),
                };
                largest_first(&mut items);
                Some(ContextPart {
                    name: part["name"].as_str()?.to_owned(),
                    tokens: part["tokens"].as_u64().filter(|tokens| *tokens > 0)?,
                    items,
                })
            })
            .collect();
        parts.sort_by_key(|part| std::cmp::Reverse(part.tokens));
        Self {
            window: answer["maxTokens"].as_u64().filter(|window| *window > 0),
            parts,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_is_in_the_context_comes_largest_first() {
        let category = |id: &str, name: &str, tokens: u64, kind: &str| json!({ "id": id, "name": name, "tokens": tokens, "kind": kind });
        let answer = json!({
            "categories": [
                category("system_tools", "System tools", 13_252, "used"),
                category("mcp_tools", "MCP tools", 902, "used"),
                category("mcp_tools_deferred", "MCP tools (deferred)", 202, "deferred"),
                category("memory_files", "Memory files", 2_900, "used"),
                category("custom_agents", "Custom agents", 0, "used"),
                category("messages", "Messages", 36_399, "used"),
                category("autocompact_buffer", "Autocompact buffer", 33_000, "buffer"),
                category("free_space", "Free space", 315_000, "free"),
            ],
            "maxTokens": 400_000,
            "memoryFiles": [
                { "path": "/home/me/.claude/CLAUDE.md", "type": "User", "tokens": 800 },
                { "path": "/work/CLAUDE.md", "type": "Project", "tokens": 2_100 },
            ],
            "mcpTools": [
                { "name": "mcp__docs__find", "serverName": "docs", "tokens": 300, "isLoaded": true },
                { "name": "mcp__notes__read", "serverName": "notes", "tokens": 202, "isLoaded": true },
                { "name": "mcp__notes__list", "serverName": "notes", "tokens": 400, "isLoaded": true },
                { "name": "mcp__notes__write", "serverName": "notes", "tokens": 202, "isLoaded": false },
            ],
        });
        let part = |name: &str, tokens, items: &[(&str, u64)]| ContextPart {
            name: name.to_owned(),
            tokens,
            items: items
                .iter()
                .map(|(name, tokens)| ((*name).to_owned(), *tokens))
                .collect(),
        };
        let files = [
            ("/work/CLAUDE.md", 2_100),
            ("/home/me/.claude/CLAUDE.md", 800),
        ];
        let expected = ContextUsage {
            window: Some(400_000),
            parts: vec![
                part("Messages", 36_399, &[]),
                part("System tools", 13_252, &[]),
                part("Memory files", 2_900, &files),
                part("MCP tools", 902, &[("notes", 602), ("docs", 300)]),
            ],
        };
        assert_eq!(ContextUsage::read(&answer), expected);
        assert_eq!(ContextUsage::read(&Value::Null), ContextUsage::default());
    }
}
