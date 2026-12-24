//! The pictures of the user's MCP servers. A tool call only names its server, so that no row stores
//! or sends a picture.

use std::collections::HashMap;
use std::sync::Arc;

use nsh_core::prelude::*;
use vanish_client::contracts::{OrchestrationV2TurnItem as Item, ServerConfig};
use vanish_client::{Phase, ServerSnapshot};
use vanish_timeline::{RowKind, ToolSource};

use super::rows::shared;

#[derive(Default)]
pub struct McpIcons {
    /// What they were asked for with: the connection and the settings.
    asked: Option<(u64, Arc<ServerConfig>)>,
    by_name: HashMap<String, SharedString>,
}

impl McpIcons {
    /// Whether to ask for them now. Only a server that hands out the user's MCP servers has them.
    pub fn follow(&mut self, server: &ServerSnapshot) -> bool {
        let connection = &server.connection;
        let Some(config) = server.config.as_ref() else {
            return false;
        };
        if connection.phase != Phase::Connected || !config.settings.mcp_gateway_enabled {
            return false;
        }
        let is_same = self.asked.as_ref().is_some_and(|(session, before)| {
            *session == connection.generation
                && (Arc::ptr_eq(before, config)
                    || before.settings.mcp_gateway_enabled
                        && before.settings.mcp_servers == config.settings.mcp_servers)
        });
        self.asked = Some((connection.generation, Arc::clone(config)));
        !is_same
    }

    /// Whether they differ from those of before.
    pub fn take(&mut self, icons: impl IntoIterator<Item = (String, String)>) -> bool {
        let icons = icons.into_iter();
        let icons = icons.filter(|(_, icon)| icon.starts_with("data:image/"));
        let icons = icons.map(|(name, icon)| (name.to_lowercase(), shared(icon)));
        let icons: HashMap<String, SharedString> = icons.collect();
        let differs = icons != self.by_name;
        self.by_name = icons;
        differs
    }

    pub fn of_server(&self, name: &str) -> Option<SharedString> {
        self.by_name.get(&name.to_lowercase()).cloned()
    }

    pub fn of_tool(&self, source: &ToolSource) -> Option<SharedString> {
        self.of_server(source.key.strip_prefix("mcp:")?)
    }
}

/// Whether a row may show one.
pub fn may_show(row: &RowKind) -> bool {
    let from_mcp = |source: Option<&Arc<ToolSource>>| {
        source.is_some_and(|source| source.key.starts_with("mcp:"))
    };
    match row {
        RowKind::Work(work) => work.entries.iter().any(|entry| {
            from_mcp(entry.tool_source.as_ref())
                || matches!(&entry.source.item, Item::SystemNotice(notice) if notice.mcp_sign_in.is_some())
        }),
        RowKind::WorkLive(live) => from_mcp(live.entry.tool_source.as_ref()),
        RowKind::WorkToggle(group) => from_mcp(group.tool_source.as_ref()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_finds_the_picture_of_its_server() {
        let mut icons = McpIcons::default();
        let picture = "data:image/png;base64,AAAA".to_owned();
        let far = "https://example.com/icon.png".to_owned();
        let sent = [
            ("Axiom".to_owned(), picture.clone()),
            ("far".to_owned(), far),
        ];
        assert!(icons.take(sent.clone()));
        assert!(!icons.take(sent));
        let tool = |key: &str| {
            icons.of_tool(&ToolSource {
                key: key.into(),
                name: "Axiom".into(),
                icon: None,
            })
        };
        assert_eq!(tool("mcp:axiom").as_deref(), Some(&*picture));
        assert_eq!(tool("mcp:far"), None);
        assert_eq!(tool("axiom"), None);
    }
}
