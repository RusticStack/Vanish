//! Webhook triggers. Their URLs work for programs on this PC and the user's own devices.

use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use vanish_contracts as wire;

use super::def::Trigger;
use super::{Error, Start, Workflows};
use crate::hook;

pub const PREFIX: &str = "wf-";
/// Headers in which senders name a delivery, kept when they send it again.
const DELIVERY_HEADERS: [&str; 6] = [
    "x-github-delivery",
    "x-gitea-delivery",
    "x-gitlab-event-uuid",
    "linear-delivery",
    "webhook-id",
    "idempotency-key",
];
const RUNS_PER_MINUTE: usize = 60;

#[derive(Debug, Clone)]
pub struct HookRequest {
    pub hook_id: String,
    pub token: String,
    pub method: String,
    pub headers: IndexMap<String, String>,
    pub query: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Started {
    Run(String),
    NotFound,
}

fn hook_id(workflow: &str, name: &str) -> String {
    let encode = |part: &str| hook::encode_component(part).replace('.', "%2E");
    format!("{PREFIX}{}.{}", encode(workflow), encode(name))
}

impl Workflows {
    async fn token(&self, hook_id: String) -> Result<String, Error> {
        let fresh = hook::new_token();
        self.write(move |tx| {
            tx.prepare_cached(
                "INSERT OR IGNORE INTO workflow_hooks (hook_id, token) VALUES (?1, ?2)",
            )?
            .execute([&hook_id, &fresh])?;
            Ok(tx
                .prepare_cached("SELECT token FROM workflow_hooks WHERE hook_id = ?1")?
                .query_row([&hook_id], |row| row.get(0))?)
        })
        .await
    }

    /// Every webhook trigger with the path that calls it.
    pub async fn hooks(&self) -> Result<Vec<wire::WorkflowHook>, Error> {
        self.enabled()?;
        let mut hooks = Vec::new();
        for definition in self.loaded().latest() {
            for trigger in &definition.triggers {
                let Trigger::Webhook { name, .. } = trigger else {
                    continue;
                };
                let id = hook_id(&definition.name, name);
                let token = self.token(id.clone()).await?;
                hooks.push(wire::WorkflowHook {
                    workflow: definition.name.clone(),
                    name: name.clone(),
                    path: format!("/api/hooks/{}/{token}", hook::encode_component(&id)),
                });
            }
        }
        Ok(hooks)
    }

    /// Starts the run a request asks for. It answers once the run is stored.
    pub async fn deliver(&self, request: HookRequest) -> Result<Started, Error> {
        if self.enabled().is_err() {
            return Ok(Started::NotFound);
        }
        let loaded = self.loaded();
        let found = loaded.latest().find_map(|definition| {
            definition
                .triggers
                .iter()
                .find_map(|trigger| match trigger {
                    Trigger::Webhook { name, key }
                        if hook_id(&definition.name, name) == request.hook_id =>
                    {
                        Some((definition.name.clone(), name.clone(), key.clone()))
                    }
                    _ => None,
                })
        });
        // A wrong token reads like an unknown hook, so the URL does not say which exist.
        let Some((workflow, name, authored)) = found else {
            return Ok(Started::NotFound);
        };
        let token = self.token(request.hook_id.clone()).await?;
        if !hook::same_secret(&request.token, &token) {
            return Ok(Started::NotFound);
        }
        let mut input = json!({
            "method": request.method,
            "headers": request.headers,
            "query": request.query,
            "body": request.body,
        });
        if let Ok(parsed) = serde_json::from_str::<Value>(&request.body) {
            input["json"] = parsed;
        }
        let mut vars = Map::new();
        vars.insert("input".to_owned(), input.clone());
        let key = authored
            .and_then(|key| key.text(&vars))
            .or_else(|| {
                DELIVERY_HEADERS.iter().find_map(|header| {
                    let value = request.headers.get(*header).filter(|v| !v.is_empty())?;
                    Some(format!("{header}:{value}"))
                })
            })
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let key = format!("hook:{}:{key}", request.hook_id);
        let (of, under) = (workflow.clone(), key.clone());
        let seen = self
            .read(move |c| {
                Ok(c.prepare_cached(
                    "SELECT 1 FROM workflow_runs WHERE workflow = ?1 AND key = ?2",
                )?
                .exists([of, under])?)
            })
            .await?;
        // A retry of a run that exists starts nothing, so it takes none of the minute.
        if !seen {
            let now = self.now_ms();
            let mut memory = self.memory();
            let recent = memory
                .hook_starts
                .entry(request.hook_id.clone())
                .or_default();
            recent.retain(|at| now - at < 60_000);
            if recent.len() >= RUNS_PER_MINUTE {
                return Err(Error::HookBusy(name));
            }
            recent.push(now);
        }
        let start = Start {
            key: Some(key),
            ..Start::default()
        };
        self.start(&workflow, input, start).await.map(Started::Run)
    }
}
