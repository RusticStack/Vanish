#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::super::{
    CodexAdapter, CodexConfig, CodexHost,
    turns::{Finish, PendingRoot},
};
use super::*;
use crate::model::{BoxFuture, RuntimePolicy, TurnInput, TurnMessage};
use crate::sessions::mcp::{McpSession, McpSessions};
use crate::testing::{Fixture, decode, folder, lost_process};
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use vanish_codex::{Codex, Launch};
use vanish_contracts::{
    OrchestrationV2ConversationMessage, OrchestrationV2Run, ServerProviderModel, ThreadId,
};

struct Host;
impl McpSessions for Host {
    fn mcp_session<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        Box::pin(std::future::ready(None))
    }
}
impl CodexHost for Host {
    fn attachments_dir(&self) -> PathBuf {
        PathBuf::new()
    }
    fn models(&self) -> Vec<ServerProviderModel> {
        Vec::new()
    }
}

/// A session with a recorded root and no process behind it.
async fn session() -> (
    State,
    u64,
    TurnInput,
    tokio::sync::mpsc::Receiver<crate::model::ProviderResult<Update>>,
) {
    let fixture = Fixture::load("recovery").unwrap();
    let mut case = fixture
        .cases
        .iter()
        .find(|c| c["name"] == "running: a turn at work / crash")
        .unwrap()
        .clone();
    case["settings"]["promptSuggestionsEnabled"] = json!(false);
    let payload = |kind: &str| {
        &case["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["type"] == kind)
            .unwrap()["payload"]
    };
    let thread: OrchestrationV2AppThread = decode(payload("thread.created"), "thread").unwrap();
    let provider_thread: OrchestrationV2ProviderThread =
        decode(payload("provider-thread.updated"), "provider thread").unwrap();
    let record = decode(payload("provider-session.attached"), "session").unwrap();
    let run: OrchestrationV2Run = decode(payload("run.created"), "run").unwrap();
    let message: OrchestrationV2ConversationMessage =
        decode(payload("message.updated"), "message").unwrap();
    let dir = folder().unwrap();
    let (env, _) = lost_process(&dir, &case).await.unwrap();
    let adapter = CodexAdapter::new(
        env,
        Arc::new(Host),
        CodexConfig {
            instance_id: run.provider_instance_id.clone(),
            launch: Launch {
                launcher: vec![],
                binary: String::new(),
                home: None,
                launch_args: String::new(),
                cwd: dir,
                env: vec![],
                clear_env: true,
                version: None,
            },
            continuation_key: String::new(),
            enabled: true,
        },
    );
    let (ours, peer) = tokio::io::duplex(8192);
    let (read, write) = tokio::io::split(ours);
    let hello = async {
        let (reader, mut writer) = tokio::io::split(peer);
        let line = tokio::io::BufReader::new(reader)
            .lines()
            .next_line()
            .await
            .unwrap()
            .unwrap();
        let init: Value = serde_json::from_str(&line).unwrap();
        let answer = json!({"id": init["id"], "result":{"userAgent":"Vanish/0.200.0"}});
        writer
            .write_all(format!("{answer}\n").as_bytes())
            .await
            .unwrap();
        writer
    };
    let (connected, _server) = tokio::join!(Codex::connect(read, write), hello);
    let mut state = State::new(adapter.shared, connected.unwrap().0, Default::default());
    let (send, receive) = tokio::sync::mpsc::channel(128);
    let token = state.add_session(
        "root".into(),
        thread.id.clone(),
        provider_thread.clone(),
        record,
        Default::default(),
        send,
    );
    let input = TurnInput {
        primary_repository: None,
        run_id: run.id,
        run_ordinal: run.ordinal,
        attempt_id: run.active_attempt_id.unwrap(),
        root_node_id: run.root_node_id.unwrap(),
        provider_thread: Box::new(provider_thread),
        provider_turn_ordinal: 1,
        native_thread_has_turns: false,
        restart_continuation_of_run_id: None,
        resume: false,
        message: TurnMessage {
            message_id: message.id.clone(),
            text: message.text.clone(),
            attachments: Vec::new(),
            carried_steer_message_ids: Vec::new(),
            origin: Box::new(message),
        },
        inline_context_length: 0,
        model_selection: run.model_selection,
        runtime_policy: RuntimePolicy {
            runtime_mode: thread.runtime_mode,
            interaction_mode: thread.interaction_mode,
            cwd: None,
            workspace: None,
            environment: Default::default(),
        },
        app_thread: Box::new(thread),
    };
    (state, token, input, receive)
}

fn spawn(name: &str) -> Spawn {
    Spawn {
        native_thread_id: name.into(),
        native_item_id: format!("spawn-{name}"),
        tool_call_id: format!("call-{name}"),
        prompt: "Check it".into(),
        title: None,
        model: Some("example".into()),
        effort: None,
        ordinal: 1,
        emit_prompt: false,
        resumed: false,
    }
}

#[tokio::test]
async fn released_parents_route_late_children_without_keeping_the_prompt() {
    let (mut state, token, template, mut receiver) = session().await;
    let now = state.now();
    let mut drain = |state: &mut State| {
        state.flush();
        let mut wakes = Vec::new();
        while let Ok(Ok(update)) = receiver.try_recv() {
            if let Update::ContinuationRequested { request, .. } = update {
                wakes.push(request.thread_id);
            }
        }
        wakes
    };
    for index in 0..3 {
        let root = format!("root:{index}");
        let child = format!("child:{index}");
        let turn = format!("turn:{index}");
        let input = Arc::new(template.clone());
        let prompt = Arc::downgrade(&input);
        state.sessions.get_mut(&token).unwrap().turns.pending = Some(PendingRoot {
            input,
            has_prompt: true,
            start_sent: true,
        });
        state.register_root_turn(token, &root, now, true);
        state.register_child(&root, spawn(&child));
        state.subagent_turn_started(&child, &turn, now);
        if index == 0 {
            state.register_child(&turn, spawn("nested"));
        }
        state.finalize_turn(&turn, Finish::new(TurnStatus::Completed, now));
        assert!(prompt.upgrade().is_some());
        state.finalize_turn(
            &root,
            Finish::new(
                if index == 1 {
                    TurnStatus::Interrupted
                } else {
                    TurnStatus::Completed
                },
                now,
            ),
        );
        assert!(prompt.upgrade().is_none());
        assert!(drain(&mut state).is_empty());
    }
    state.subagent_turn_started("child:0", "after", now);
    state.finalize_turn("after", Finish::new(TurnStatus::Completed, now));
    assert_eq!(
        drain(&mut state),
        std::slice::from_ref(&template.app_thread.id)
    );
    state.subagent_turn_started("nested", "late", now);
    assert!(state.is_descendant("late", "root:0"));
    state.finalize_turn("late", Finish::new(TurnStatus::Completed, now));
    assert!(drain(&mut state).is_empty());
    state.subagent_turn_started("child:1", "orphan", now);
    assert!(!state.turns.contains_key("orphan"));
    assert!(state.remove_session(token));
    assert!(state.turns.is_empty() && !state.subagents.knows("child:0"));
    assert!(state.subagents.model_of("child:0").is_none());
}
