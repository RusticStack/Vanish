//! Readable titles of the tools `agy` directs its swarm with. It reports them by name only, as
//! `Run swarm` or `Running post_message`.

use serde_json::Value;
use vanish_acp::ToolState;

/// What the call does; `None` for every other tool.
pub(super) fn title(state: &ToolState) -> Option<String> {
    let named = state.text_field("title")?;
    let name = named
        .strip_prefix("Running ")
        .or_else(|| {
            let name = named.strip_prefix("Run ")?;
            Some(name.strip_suffix('?').unwrap_or(name))
        })
        .filter(|name| is_swarm_tool(name))?;
    let meta = state.meta().unwrap_or(&Value::Null);
    if meta["is_mcp_tool_call"] == true {
        return None;
    }
    if matches!(name, "invoke_subagent" | "start_subagent") {
        if !matches!(state.kind(), None | Some("other")) {
            return None;
        }
        // This is the launch receipt. It need not say how the worker finished.
        let input = state.input().unwrap_or(&Value::Null);
        let role = ["Role", "TypeName"]
            .iter()
            .filter_map(|field| input[*field].as_str())
            .map(str::trim)
            .find(|value| !value.is_empty());
        return Some(role.map_or_else(
            || "Launch subagent".to_owned(),
            |role| format!("Launch subagent · {role}"),
        ));
    }
    let swarm = &meta["antigravity"]["swarm"];
    let tool = swarm["tool"]
        .as_str()
        .filter(|tool| is_swarm_tool(tool))
        .unwrap_or(name);
    let fits = match state.text_field("kind") {
        None | Some("other") => true,
        Some("read") => tool == "read_board",
        Some("think") => tool == "swarm_wait",
        Some(_) => false,
    };
    if !fits {
        return None;
    }
    let input = state.input().unwrap_or(&Value::Null);
    let text = |key: &str| input[key].as_str().map_or("", str::trim);
    let channel = text("channel").trim_start_matches('#');
    Some(match tool {
        "swarm" => {
            let action = swarm["action"]
                .as_str()
                .map(str::trim)
                .filter(|action| !action.is_empty())
                .unwrap_or_else(|| text("action"));
            directing(action, input, &text)
        }
        "post_message" if matches!(channel, "" | "main") => "Post to swarm board".to_owned(),
        "post_message" => format!("Post to #{channel}"),
        "read_board" if input["status"] == true => "Read swarm status".to_owned(),
        "read_board" if matches!(channel, "" | "main" | "*") => "Read swarm board".to_owned(),
        "read_board" => format!("Read #{channel}"),
        _ => "Wait for swarm board".to_owned(),
    })
}

fn is_swarm_tool(name: &str) -> bool {
    matches!(
        name,
        "swarm"
            | "post_message"
            | "read_board"
            | "swarm_wait"
            | "invoke_subagent"
            | "start_subagent"
    )
}

fn directing<'a>(action: &str, input: &Value, text: &impl Fn(&str) -> &'a str) -> String {
    let name = text("name").trim_start_matches('@');
    let or = |value: &str, with: String, without: &str| {
        if value.is_empty() {
            without.to_owned()
        } else {
            with
        }
    };
    match action.to_lowercase().as_str() {
        "add" => {
            let tasks = input["tasks"].as_array().map_or(0, Vec::len);
            let number = input["n"].as_u64().and_then(|n| usize::try_from(n).ok());
            let count = tasks.max(number.unwrap_or(0));
            if count > 1 {
                let names = or(name, format!(" (@{name}-1..{count})"), "");
                return format!("Add {count} swarm workers{names}");
            }
            or(
                name,
                format!("Add swarm worker @{name}"),
                "Add swarm worker",
            )
        }
        "kill" => or(
            name,
            format!("Stop swarm worker @{name}"),
            "Stop swarm worker",
        ),
        "status" => "Check swarm status".to_owned(),
        "models" => "List swarm models".to_owned(),
        "model" => {
            let model = text("model");
            match (name, model) {
                ("", _) => or(
                    model,
                    format!("Switch swarm model to {model}"),
                    "Switch swarm model",
                ),
                (_, "") => format!("Switch swarm model for @{name}"),
                _ => format!("Switch @{name} model to {model}"),
            }
        }
        "title" => {
            let title = text("title");
            or(
                title,
                format!("Set swarm title \"{title}\""),
                "Set swarm title",
            )
        }
        "channel" => {
            let (op, channel) = (text("op"), text("channel").trim_start_matches('#'));
            let on = or(channel, format!(" #{channel}"), "");
            or(
                op,
                format!("Swarm channel {op}{on}"),
                "Manage swarm channels",
            )
        }
        "join" => {
            let swarm = text("swarm");
            or(swarm, format!("Join swarm {swarm}"), "Join swarm")
        }
        _ => "Run swarm".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn swarm_calls_say_what_they_do() {
        let title = |call: Value| {
            let mut state = ToolState::default();
            state.apply(&call);
            title(&state)
        };
        let run = |tool: &str, input: Value| {
            title(json!({"title": tool, "kind": "other", "rawInput": input}))
        };
        for (tool, input, expected) in [
            (
                "Run swarm",
                json!({"action": "add", "name": "@author"}),
                "Add swarm worker @author",
            ),
            (
                "Run swarm?",
                json!({"action": "add", "name": "w", "n": 3}),
                "Add 3 swarm workers (@w-1..3)",
            ),
            (
                "Running swarm",
                json!({"action": "add", "tasks": ["a", "b"]}),
                "Add 2 swarm workers",
            ),
            (
                "Run swarm",
                json!({"action": "kill", "name": "author"}),
                "Stop swarm worker @author",
            ),
            (
                "Run swarm",
                json!({"action": "model", "name": "a", "model": "pro"}),
                "Switch @a model to pro",
            ),
            (
                "Run swarm",
                json!({"action": "channel", "op": "create", "channel": "#ui"}),
                "Swarm channel create #ui",
            ),
            ("Run swarm", json!({}), "Run swarm"),
            (
                "Run invoke_subagent",
                json!({"Role":"Maple Responder","TypeName":"self"}),
                "Launch subagent · Maple Responder",
            ),
            (
                "Running start_subagent",
                json!({"TypeName":"Reviewer"}),
                "Launch subagent · Reviewer",
            ),
            (
                "Run post_message",
                json!({"text": "Hello"}),
                "Post to swarm board",
            ),
            ("Run post_message", json!({"channel": "#ui"}), "Post to #ui"),
            (
                "Running read_board",
                json!({"status": true}),
                "Read swarm status",
            ),
            ("Run swarm_wait?", json!({}), "Wait for swarm board"),
        ] {
            assert_eq!(run(tool, input).as_deref(), Some(expected));
        }
        assert_eq!(run("Run schedule", json!({})), None);
        assert_eq!(
            title(json!({"title": "Run swarm", "kind": "execute"})),
            None
        );
        let of_a_server = json!({"title": "Run swarm", "_meta": {"is_mcp_tool_call": true}});
        assert_eq!(title(of_a_server), None);
        assert_eq!(
            title(json!({"title":"Run invoke_subagent","_meta":{"is_mcp_tool_call":true}})),
            None
        );
    }
}
