//! What the agents' tools ask of the server besides its services.

use std::path::PathBuf;
use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use vanish_contracts::{
    EnvironmentId, ExecutionEnvironmentDescriptor, HostPressure, HostResourcesSnapshot, ProjectId,
    ProviderDriverKind, ProviderInstanceId, SecretRequestError, ServerProvider, ThreadId,
    TurnItemId,
};
use vanish_core::dispatch::launch::LaunchHost;
use vanish_core::model::BoxFuture;
use vanish_core::pulls::PullRequests;
use vanish_core::sessions::Sessions;
use vanish_device::Devices;
use vanish_github::pull::{PullRef, PullRequest};
use vanish_mcp::elsewhere::Others;
use vanish_mcp::host::{
    AgentConfig, Bridge, Browser, ConfigFormat, Devices as DeviceTools, Fresh, Host, HostAnswer,
    PagePicture, PageShot, PictureError, Saved, SecretError,
};
use vanish_mcp::token::Origin;
use vanish_preview::{Preview, ToolCaller, ToolContent};
use vanish_providers::registry::Providers;
use vanish_workspace::attachments::thread_segment;

use super::elsewhere::OtherComputers;
use super::secret_requests::{self, SecretRequests};
use super::source::Source;
use crate::environment::Environment;
use crate::mcp_starts;
use crate::methods::machine::Machine;

pub(crate) struct ToolHost {
    pub(crate) environment: Arc<Environment>,
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) providers: Providers,
    pub(crate) launch: Arc<dyn LaunchHost>,
    pub(crate) source: Arc<Source>,
    pub(crate) pulls: PullRequests,
    pub(crate) machine: Arc<Machine>,
    pub(crate) secrets: Arc<SecretRequests>,
    pub(crate) preview: Preview,
    pub(crate) devices: Devices,
    pub(crate) starts: mpsc::UnboundedSender<mcp_starts::Event>,
    /// As it was at the start; only the name can change.
    pub(crate) descriptor: ExecutionEnvironmentDescriptor,
    /// Not there when the server listens on a socket file only.
    pub(crate) origin: Option<String>,
    pub(crate) bridge: Option<Bridge>,
    pub(crate) runtime: Handle,
    pub(crate) others: OtherComputers,
}

fn told(error: &SecretRequestError) -> SecretError {
    SecretError(error.to_string())
}

impl Browser for ToolHost {
    fn call<'a>(
        &'a self,
        origin: &'a Origin,
        tool: &'a str,
        input: Value,
    ) -> BoxFuture<'a, HostAnswer> {
        let caller = ToolCaller {
            environment_id: self.environment.id.clone(),
            thread_id: origin.thread_id.clone(),
            session: origin.instance_id.to_string(),
            attachments: thread_segment(origin.thread_id.as_str())
                .unwrap_or_else(|| "preview".to_owned()),
        };
        Box::pin(async move {
            let answer = self.preview.tool(&caller, tool, input).await;
            let part = |part| match part {
                ToolContent::Text(text) => json!({"type": "text", "text": text}),
                ToolContent::Image(png) => {
                    json!({"type": "image", "data": png, "mimeType": "image/png"})
                }
            };
            HostAnswer {
                content: answer.content.into_iter().map(part).collect(),
                structured: answer.structured,
                is_error: answer.is_error,
            }
        })
    }
}

impl DeviceTools for ToolHost {
    fn call<'a>(
        &'a self,
        origin: &'a Origin,
        tool: &'a str,
        input: Value,
    ) -> BoxFuture<'a, HostAnswer> {
        use vanish_device::ToolContent;
        Box::pin(async move {
            let answer = self.devices.tool(&origin.thread_id, tool, &input).await;
            let part = |part| match part {
                ToolContent::Text(text) => json!({"type": "text", "text": text}),
                ToolContent::Jpeg(data) => {
                    json!({"type": "image", "data": data, "mimeType": "image/jpeg"})
                }
            };
            HostAnswer {
                content: answer.content.into_iter().map(part).collect(),
                structured: None,
                is_error: answer.is_error,
            }
        })
    }
}

impl Host for ToolHost {
    fn browser(&self) -> Option<&dyn Browser> {
        Some(self)
    }

    fn devices(&self) -> Option<&dyn DeviceTools> {
        Some(self)
    }

    fn others(&self) -> Option<&dyn Others> {
        Some(&self.others)
    }

    fn environment_id(&self) -> EnvironmentId {
        self.environment.id.clone()
    }

    /// No program Vanish works with gets more models from a folder.
    fn providers<'a>(
        &'a self,
        _folder: Option<&'a str>,
        fresh: Fresh<'a>,
    ) -> BoxFuture<'a, Vec<ServerProvider>> {
        Box::pin(async move {
            match fresh {
                Fresh::Known => {}
                Fresh::Of(ids) => {
                    for id in ids {
                        self.providers.refresh_account(id).await;
                    }
                }
                Fresh::All => {
                    self.providers.refresh().await;
                    for account in self.providers.accounts() {
                        if account.antigravity().is_none() {
                            continue;
                        }
                        let id = account.id();
                        if let Err(detail) = self.providers.refresh_models(id).await {
                            tracing::warn!(detail, account = %id, "could not read the models again");
                        }
                    }
                }
            }
            self.providers.snapshots().to_vec()
        })
    }

    fn picture(&self, page: PageShot) -> BoxFuture<'_, Result<PagePicture, PictureError>> {
        let shot = vanish_preview::PageShot {
            html: page.html,
            width: page.width,
            scale: page.scale,
            max_height: page.max_height,
            transparent: page.transparent,
            fragment: String::new(),
            limit: page.limit,
            install: page.install,
        };
        Box::pin(async move {
            let drawn = self.preview.picture(&shot).await;
            let drawn = drawn.map_err(|error| PictureError(error.to_string()))?;
            let line =
                |line: vanish_preview::PageMessage| json!({"level": line.level, "text": line.text});
            Ok(PagePicture {
                png: drawn.png,
                width: drawn.width,
                content_height: drawn.content_height,
                captured_height: drawn.captured_height,
                console: drawn.console.into_iter().map(line).collect(),
            })
        })
    }

    fn driver(&self, instance: &ProviderInstanceId) -> Option<ProviderDriverKind> {
        self.sessions
            .adapter(instance)
            .map(|adapter| adapter.driver().clone())
    }

    fn worktrees(&self) -> Arc<dyn LaunchHost> {
        Arc::clone(&self.launch)
    }

    fn checkout_changed(&self, path: &str) {
        let (source, path) = (Arc::downgrade(&self.source), path.to_owned());
        self.runtime.spawn(async move {
            let Some(source) = Weak::upgrade(&source) else {
                return;
            };
            if let Err(error) = source.broadcaster.refresh_status(&path, true).await {
                tracing::debug!(%error, path, "could not read a changed checkout");
            }
        });
    }

    fn origin(&self) -> Option<String> {
        self.origin.clone()
    }

    fn bridge(&self) -> Option<Bridge> {
        self.bridge.clone()
    }

    fn mcp_server_signed_in(&self, server: &str) {
        // Nobody listens any more while the server ends.
        let _ = self
            .starts
            .send(mcp_starts::Event::SignedIn(server.to_owned()));
    }

    /// Those of the login shell are this process's own, see `login`.
    fn variable(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    /// Not Claude's: the file with its servers holds its account as well.
    fn agent_configs(&self) -> (Vec<AgentConfig>, PathBuf) {
        let mut configs: Vec<AgentConfig> = Vec::new();
        for account in self.providers.accounts() {
            let config = if let Some(codex) = account.codex() {
                Some(("Codex", codex.config_file(), ConfigFormat::Toml))
            } else {
                let folder = account.antigravity().and_then(|own| own.gemini_folder());
                folder.map(|folder| {
                    let file = folder.join("antigravity").join("mcp_config.json");
                    ("Antigravity", file, ConfigFormat::Json)
                })
            };
            let Some((agent, path, format)) = config.filter(|_| account.enabled()) else {
                continue;
            };
            let snapshot = self.providers.snapshot(account.id());
            let known = configs.iter().any(|own| own.path == path);
            if let Some(snapshot) = snapshot.filter(|_| !known) {
                configs.push(AgentConfig {
                    agent,
                    driver: snapshot.driver,
                    path,
                    format,
                });
            }
        }
        (configs, self.environment.home.clone())
    }

    fn environment(&self) -> BoxFuture<'_, ExecutionEnvironmentDescriptor> {
        Box::pin(std::future::ready(ExecutionEnvironmentDescriptor {
            label: self.environment.label(),
            ..self.descriptor.clone()
        }))
    }

    fn machine(&self) -> BoxFuture<'_, (HostResourcesSnapshot, HostPressure)> {
        Box::pin(async move {
            let resources = &self.machine.resources;
            tokio::join!(resources.read(), resources.pressure())
        })
    }

    fn pull_request<'a>(
        &'a self,
        pull: &'a PullRef,
    ) -> BoxFuture<'a, Result<PullRequest, vanish_github::Error>> {
        Box::pin(self.pulls.read(pull))
    }

    fn refresh_pull_requests(&self, pulls: Vec<PullRef>) {
        self.pulls.refresh(pulls);
    }

    fn saved_secret<'a>(
        &'a self,
        thread: &'a ThreadId,
        item: &'a TurnItemId,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(self.secrets.saved_ref(thread, item))
    }

    fn take_secret<'a>(
        &'a self,
        project: &'a ProjectId,
        name: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>> {
        Box::pin(async move {
            let taken = self.secrets.consume(name, project).await;
            taken.map_err(|error| told(&error))
        })
    }

    fn secret_to_file<'a>(
        &'a self,
        thread: &'a ThreadId,
        item: &'a TurnItemId,
    ) -> BoxFuture<'a, Result<Saved, SecretError>> {
        Box::pin(async move {
            match self.secrets.save_to_file(thread, item).await {
                Ok(secret_requests::Saved::File(path)) => Ok(Saved::File(path)),
                Ok(secret_requests::Saved::Files(paths)) => Ok(Saved::Files(paths)),
                Err(error) => Err(told(&error)),
            }
        })
    }

    fn pasted_secret<'a>(
        &'a self,
        thread: &'a ThreadId,
        namespace: &'a str,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>> {
        Box::pin(async move {
            let saved = self
                .secrets
                .save_pasted(thread, namespace, key, value.to_owned())
                .await;
            saved.map_err(|error| told(&error))
        })
    }
}
