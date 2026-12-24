//! The client of the apps, connected to the program under test.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vanish_client::chat::TurnItem;
use vanish_client::contracts::{Rpc, methods as m};
use vanish_client::{
    ChatKey, ChatSnapshot, Client, CommandError, Options, Phase, ServerKey, ServerTarget,
};

use crate::common::Program;

pub struct Peer {
    pub client: Client,
    pub key: ServerKey,
}

impl Peer {
    pub fn connect(program: &Program) -> Self {
        let client = Client::start(Options::default()).unwrap();
        let key = ServerKey::new("server");
        let url = format!("ws://127.0.0.1:{}", program.port);
        client.add_server(ServerTarget::new(key.clone(), "Test", url));
        let began = Instant::now();
        while client.connection(&key).map(|status| status.phase) != Some(Phase::Connected) {
            assert!(
                began.elapsed() < Duration::from_secs(90),
                "not connected: {:?}",
                client.connection(&key)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Self { client, key }
    }

    pub fn call<M: Rpc>(&self, input: Value) -> Result<Value, CommandError>
    where
        M::Input: serde::de::DeserializeOwned + serde::Serialize,
        M::Output: serde::de::DeserializeOwned + serde::Serialize + Send + 'static,
    {
        let input: M::Input = serde_json::from_value(input).unwrap();
        let answer = self.client.call::<M>(self.key.clone(), &input).wait()?;
        Ok(serde_json::to_value(answer).unwrap())
    }

    pub fn create_project(&self, folder: &std::path::Path) {
        let created = self
            .call::<m::ProjectsMutate>(json!({
                "type": "project.create",
                "commandId": "command:project",
                "projectId": "project-one",
                "title": "One",
                "workspaceRoot": folder.to_str().unwrap(),
            }))
            .unwrap();
        assert_eq!(created["title"], "One");
    }

    /// In the project of [`Self::create_project`], with the replay agent.
    pub fn create_chat(&self, model: &str) -> ChatKey {
        self.create_chat_with(&json!({ "instanceId": "devReplay", "model": model }))
    }

    pub fn create_chat_with(&self, selection: &Value) -> ChatKey {
        self.call::<m::DispatchCommand>(json!({
            "type": "thread.create",
            "commandId": "command:thread",
            "createdBy": "user",
            "creationSource": "web",
            "threadId": "thread-one",
            "projectId": "project-one",
            "title": "A chat",
            "modelSelection": selection,
            "runtimeMode": "full-access",
            "interactionMode": "default",
            "branch": null,
            "worktreePath": null,
        }))
        .unwrap();
        ChatKey::new(self.key.clone(), "thread-one")
    }

    /// The first message of that chat.
    pub fn say(&self, text: &str) {
        self.call::<m::DispatchCommand>(json!({
            "type": "message.dispatch",
            "commandId": "command:message",
            "createdBy": "user",
            "creationSource": "web",
            "threadId": "thread-one",
            "messageId": "message-one",
            "text": text,
            "attachments": [],
            "dispatchMode": { "type": "start_immediately" },
        }))
        .unwrap();
    }

    /// The first finished answer.
    pub fn wait_for_answer(&self, key: &ChatKey) -> String {
        let answer = |chat: &ChatSnapshot| {
            let mut items = chat.data.iter().flat_map(|data| data.turn_items.values());
            items.find_map(|item| match &**item {
                TurnItem::AssistantMessage(answer) if !answer.streaming => {
                    Some(answer.text.clone())
                }
                _ => None,
            })
        };
        let began = Instant::now();
        let answer = loop {
            if let Some(answer) = self.client.chat(key).and_then(|chat| answer(&chat)) {
                break answer;
            }
            assert!(
                began.elapsed() < Duration::from_secs(90),
                "no answer: {:?}",
                self.client.chat(key)
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        println!("answered after {:?}", began.elapsed());
        answer
    }
}
