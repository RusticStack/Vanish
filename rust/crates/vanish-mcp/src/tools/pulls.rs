//! The pull requests of a chat: linking, listing and watching them (`toolkits/pullRequests`,
//! `PullRequestWatchService.ts`).

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use vanish_contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2DomainEvent as Event, OrchestrationV2ThreadShell as Shell, PullRequestState,
    PullRequestWatchUntil, ThreadId, ThreadPullRequestLink as Link,
    ThreadPullRequestLinkSource as Source,
};
use vanish_core::decide::pull_requests::legacy_link;
use vanish_core::threads::Threads;
use vanish_github::model::{ChecksState, State};
use vanish_github::pull::{PullRef, TargetInput, resolve_target};

use super::Answer;
use crate::caller::{Call, command};
use crate::chains::{Chain, Key, chains, key, key_of};
use crate::error::ToolError;
use crate::ids::uuid;

const LISTED: usize = 50;
/// What a subagent tells its parent, which owns the pull request.
const REPORT: &str = "End your reply with: PR <full URL>, head <SHA>, checks and reviews <state>.";
const ALREADY_PASSED: &str = "Checks already pass on this head, so no wake will come for them. Act on that now; the watch still wakes you on later changes.";
const LINK: &str = "Could not link the pull request.";
const UNLINK: &str = "Could not unlink the pull request.";
const LIST: &str = "Could not list the pull request.";
const WATCH: &str = "Could not change whether the pull request is watched.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PullInput {
    thread_id: Option<ThreadId>,
    url: Option<String>,
    repository: Option<String>,
    number: Option<u64>,
    host: Option<String>,
    until: Option<PullRequestWatchUntil>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LinkAllInput {
    thread_id: Option<ThreadId>,
    urls: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UnlinkAllInput {
    thread_id: Option<ThreadId>,
    states: Vec<PullRequestState>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ListInput {
    thread_id: Option<ThreadId>,
    #[serde(default)]
    states: Vec<PullRequestState>,
    cursor: Option<String>,
}

struct Target {
    pull: PullRef,
    url: String,
}

impl Target {
    fn key(&self) -> Key {
        key(&self.pull.host, &self.pull.repository, self.pull.number)
    }

    fn shown(&self) -> Value {
        json!({
            "host": self.pull.host,
            "repository": self.pull.repository,
            "number": self.pull.number,
            "url": self.url,
        })
    }
}

#[derive(Clone)]
struct Stop {
    call: u64,
    /// The newest call there was when it stopped.
    through: u64,
    /// Which watch it ended.
    started_at: String,
}

type Watched = (ThreadId, Key);

/// Calls count in the order they arrive: a start that is slow to ask GitHub must not undo a stop
/// that came after it.
#[derive(Default)]
struct Order {
    last: u64,
    running: BTreeSet<u64>,
    stopped_by: HashMap<Watched, u64>,
    stops: HashMap<Watched, Stop>,
}

#[derive(Default)]
pub(crate) struct Watches {
    order: Mutex<Order>,
    changing: tokio::sync::Mutex<()>,
}

struct Turn<'a> {
    watches: &'a Watches,
    call: u64,
}

impl Watches {
    fn order(&self) -> MutexGuard<'_, Order> {
        self.order.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn turn(&self) -> Turn<'_> {
        let mut order = self.order();
        order.last += 1;
        let call = order.last;
        order.running.insert(call);
        Turn {
            watches: self,
            call,
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut order = self.watches.order();
        order.running.remove(&self.call);
        let oldest = order.running.first().copied().unwrap_or(u64::MAX);
        order.stopped_by.retain(|_, call| *call >= oldest);
        order.stops.retain(|_, stop| stop.through >= oldest);
    }
}

fn text(message: &str) -> ToolError {
    ToolError::Text(message.to_owned())
}

/// Every link of the chat, also those the user took out of a stack.
fn all_links(shell: &Shell) -> Vec<Link> {
    if let Some(links) = &shell.pull_requests {
        return links.clone();
    }
    let legacy = shell.linked_pull_request.as_ref();
    let legacy = legacy.and_then(Option::as_ref).map(legacy_link);
    legacy.into_iter().collect()
}

fn links_of(shell: &Shell) -> Vec<Link> {
    let mut links = all_links(shell);
    links.retain(|link| link.source != Source::StackDismissed);
    links
}

fn is_subagent(shell: &Shell) -> bool {
    shell.lineage.relationship_to_parent == Some(Relationship::Subagent)
}

fn reported(mut result: Value, shell: &Shell) -> Value {
    if is_subagent(shell) {
        result["next"] = json!(REPORT);
    }
    result
}

fn state_of(link: &Link) -> Option<PullRequestState> {
    link.snapshot.as_ref().map(|snapshot| snapshot.state)
}

/// Groups in the order their first member came.
fn grouped<T, K: PartialEq>(all: impl IntoIterator<Item = T>, by: impl Fn(&T) -> K) -> Vec<Vec<T>> {
    let mut groups: Vec<(K, Vec<T>)> = Vec::new();
    for one in all {
        let key = by(&one);
        match groups.iter_mut().find(|(other, _)| *other == key) {
            Some((_, group)) => group.push(one),
            None => groups.push((key, vec![one])),
        }
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

fn by_repository(pulls: &[&PullRef]) -> Value {
    let groups = grouped(pulls.iter().copied(), |pull| (&pull.host, &pull.repository));
    groups
        .iter()
        .map(|group| {
            json!({
                "host": group[0].host,
                "repository": group[0].repository,
                "numbers": group.iter().map(|pull| pull.number).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// A place in the list, not an index: what was returned already may be unlinked meanwhile.
fn position(link: &Link) -> String {
    format!(
        "{} {} {} {:010}",
        link.linked_at, link.host, link.repository, link.number
    )
}

fn entry(link: &Link, chains: &[Chain<'_>]) -> Value {
    let own = key_of(link);
    let stack = chains
        .iter()
        .filter(|chain| chain.layers.len() > 1)
        .find_map(|chain| {
            let (_, depth) = chain
                .layers
                .iter()
                .find(|(layer, _)| key_of(layer) == own)?;
            Some(json!({
                "kind": kind(chain),
                "position": depth + 1,
                "size": chain.layers.len(),
            }))
        });
    let known = link.snapshot.as_ref();
    json!({
        "host": link.host.trim().to_lowercase(),
        "repository": link.repository,
        "number": link.number,
        "url": link.url,
        "source": link.source,
        "watching": link.watch.is_some(),
        "state": known.map(|known| known.state),
        "title": known.map(|known| &known.title),
        "headBranch": known.map(|known| &known.head_branch),
        "baseBranch": known.map(|known| &known.base_branch),
        "isDraft": known.map(|known| known.is_draft),
        "stack": stack,
    })
}

fn kind(chain: &Chain<'_>) -> &'static str {
    if chain.native { "native" } else { "derived" }
}

impl Call<'_> {
    async fn pulls_of(&self, id: &ThreadId, what: &str) -> Result<Shell, ToolError> {
        let shell = self.shell(id).await.map_err(|_| text(what))?;
        shell.ok_or_else(|| ToolError::Text(format!("Thread {id} was not found.")))
    }

    fn named_thread(&self, id: Option<ThreadId>) -> ThreadId {
        id.unwrap_or_else(|| self.thread_id().clone())
    }

    async fn pull_target(&self, shell: &Shell, input: &PullInput) -> Result<Target, ToolError> {
        let named = |project| {
            resolve_target(
                TargetInput {
                    url: input.url.as_deref(),
                    repository: input.repository.as_deref(),
                    number: input.number,
                    host: input.host.as_deref(),
                },
                project,
            )
        };
        // Only what says less than a whole address needs the project's own repository.
        let pull = match input.url.as_deref().and_then(PullRef::from_url) {
            Some(pull) => pull,
            None => {
                let project = self.find_project(&shell.project_id).await?;
                let own = match project {
                    Some(project) => {
                        let root = Path::new(&project.workspace_root);
                        self.mcp.source.repository(root, None).await
                    }
                    None => None,
                };
                named(own.as_ref()).map_err(|error| ToolError::Text(error.to_string()))?
            }
        };
        Ok(Target {
            url: input.url.clone().unwrap_or_else(|| pull.url()),
            pull,
        })
    }

    async fn change_link(
        &self,
        threads: &Threads,
        thread: &ThreadId,
        kind: &str,
        pull: &PullRef,
        more: Map<String, Value>,
        what: &str,
    ) -> Result<(), ToolError> {
        let mut change = json!({
            "type": format!("thread.pull-request.{kind}"),
            "commandId": format!("server:mcp-pr-{kind}:{thread}:{}", uuid()),
            "threadId": thread,
            "host": pull.host,
            "repository": pull.repository,
            "number": pull.number,
        });
        if let Some(change) = change.as_object_mut() {
            change.extend(more);
        }
        match threads.dispatch(command(change)?).await {
            Ok(_) => Ok(()),
            Err(error) => {
                tracing::warn!(%thread, %error, "{what}");
                Err(text(what))
            }
        }
    }

    async fn add_link(
        &self,
        threads: &Threads,
        thread: &ThreadId,
        target: &Target,
    ) -> Result<(), ToolError> {
        let mut more = Map::new();
        more.insert("url".to_owned(), json!(target.url));
        more.insert("source".to_owned(), json!("agent"));
        self.change_link(threads, thread, "link", &target.pull, more, LINK)
            .await
    }

    pub(super) async fn link_pull(&self, input: PullInput) -> Answer {
        let id = self.named_thread(input.thread_id.clone());
        let (_, threads) = self.acts_on(&[&id]).await?;
        let shell = self.pulls_of(&id, LINK).await?;
        let target = self.pull_target(&shell, &input).await?;
        let linked = links_of(&shell)
            .iter()
            .any(|link| key_of(link) == target.key());
        if linked {
            // A settled chat is not read again by itself, so this is how an agent gets the
            // newest state.
            self.mcp
                .host
                .refresh_pull_requests(vec![target.pull.clone()]);
        } else {
            self.add_link(&threads, &id, &target).await?;
        }
        let mut result = target.shown();
        result["alreadyLinked"] = json!(linked);
        Ok(reported(result, &shell))
    }

    pub(super) async fn link_pulls(&self, input: LinkAllInput) -> Answer {
        let id = self.named_thread(input.thread_id);
        let (_, threads) = self.acts_on(&[&id]).await?;
        let shell = self.pulls_of(&id, LINK).await?;
        let mut targets: Vec<Target> = Vec::new();
        let mut invalid = Vec::new();
        for url in input.urls {
            match PullRef::from_url(&url) {
                Some(pull) => {
                    let target = Target { pull, url };
                    if targets.iter().all(|other| other.key() != target.key()) {
                        targets.push(target);
                    }
                }
                None => invalid.push(url),
            }
        }
        let links = links_of(&shell);
        let (old, fresh): (Vec<&Target>, Vec<&Target>) = targets
            .iter()
            .partition(|target| links.iter().any(|link| key_of(link) == target.key()));
        for target in &fresh {
            self.add_link(&threads, &id, target).await?;
        }
        let pulls = |targets: &[&Target]| -> Value {
            let pulls: Vec<&PullRef> = targets.iter().map(|target| &target.pull).collect();
            by_repository(&pulls)
        };
        if !old.is_empty() {
            let again = old.iter().map(|target| target.pull.clone()).collect();
            self.mcp.host.refresh_pull_requests(again);
        }
        let mut result = json!({
            "linked": pulls(&fresh),
            "alreadyLinked": pulls(&old),
            "linkedCount": targets.len(),
        });
        if !invalid.is_empty() {
            result["invalidUrls"] = json!(invalid);
        }
        Ok(reported(result, &shell))
    }

    pub(super) async fn unlink_pull(&self, input: PullInput) -> Answer {
        let id = self.named_thread(input.thread_id.clone());
        let (_, threads) = self.acts_on(&[&id]).await?;
        let shell = self.pulls_of(&id, UNLINK).await?;
        let target = self.pull_target(&shell, &input).await?;
        let linked = links_of(&shell)
            .iter()
            .any(|link| key_of(link) == target.key());
        if linked {
            self.change_link(&threads, &id, "unlink", &target.pull, Map::new(), UNLINK)
                .await?;
        }
        Ok(json!({
            "host": target.pull.host,
            "repository": target.pull.repository,
            "number": target.pull.number,
            "wasLinked": linked,
        }))
    }

    pub(super) async fn unlink_pulls(&self, input: UnlinkAllInput) -> Answer {
        let id = self.named_thread(input.thread_id);
        let (_, threads) = self.acts_on(&[&id]).await?;
        let shell = self.pulls_of(&id, UNLINK).await?;
        let links = links_of(&shell);
        let ended: Vec<(PullRef, PullRequestState)> = links
            .iter()
            .filter_map(|link| {
                let state = state_of(link).filter(|state| input.states.contains(state))?;
                let host = link.host.trim().to_lowercase();
                let repository = link.repository.trim().to_lowercase();
                Some((PullRef::new(host, repository, link.number), state))
            })
            .collect();
        for (pull, _) in &ended {
            self.change_link(&threads, &id, "unlink", pull, Map::new(), UNLINK)
                .await?;
        }
        let groups = grouped(&ended, |(pull, state)| {
            (&pull.host, &pull.repository, *state)
        });
        let unlinked: Value = groups
            .iter()
            .map(|group| {
                let (first, state) = group[0];
                json!({
                    "host": first.host,
                    "repository": first.repository,
                    "state": state,
                    "numbers": group.iter().map(|(pull, _)| pull.number).collect::<Vec<_>>(),
                })
            })
            .collect();
        Ok(json!({
            "unlinked": unlinked,
            "unlinkedCount": ended.len(),
            "remaining": links.len() - ended.len(),
        }))
    }

    pub(super) async fn list_pulls(&self, input: ListInput) -> Answer {
        self.reads().await?;
        let id = self.named_thread(input.thread_id);
        let shell = self.pulls_of(&id, LIST).await?;
        let links = links_of(&shell);
        let visible: Vec<&Link> = links.iter().collect();
        let chains = chains(&visible);
        let mut found: Vec<(String, &Link)> = visible
            .into_iter()
            .filter(|link| {
                let state = state_of(link).unwrap_or(PullRequestState::Open);
                input.states.is_empty() || input.states.contains(&state)
            })
            .map(|link| (position(link), link))
            .filter(|(position, _)| input.cursor.as_ref().is_none_or(|from| position > from))
            .collect();
        found.sort_by(|(left, _), (right, _)| left.cmp(right));
        let more = found.len() > LISTED;
        found.truncate(LISTED);
        let next = found.last().filter(|_| more).map(|(position, _)| position);
        let shown: Vec<Key> = found.iter().map(|(_, link)| key_of(link)).collect();
        // Stacks with a pull request on this page, whole.
        let stacks: Value = chains
            .iter()
            .filter(|chain| {
                chain
                    .layers
                    .iter()
                    .any(|(layer, _)| shown.contains(&key_of(layer)))
            })
            .map(|chain| {
                let numbers: Vec<u64> = chain.layers.iter().map(|(link, _)| link.number).collect();
                json!({ "kind": kind(chain), "numbers": numbers })
            })
            .collect();
        let pulls: Value = found.iter().map(|(_, link)| entry(link, &chains)).collect();
        Ok(json!({ "pullRequests": pulls, "chains": stacks, "nextCursor": next }))
    }

    pub(super) async fn watch_pull(&self, input: PullInput, watching: bool) -> Answer {
        let watches = &self.mcp.watches;
        let turn = watches.turn();
        let id = self.named_thread(input.thread_id.clone());
        let (_, threads) = self.acts_on(&[&id]).await?;
        let shell = self.pulls_of(&id, WATCH).await?;
        let target = self.pull_target(&shell, &input).await?;
        let links = links_of(&shell);
        // A link made before a repository was renamed keeps the old name; its address has the
        // new one.
        let before = links
            .iter()
            .find(|link| key_of(link) == target.key())
            .or_else(|| {
                links.iter().find(|link| {
                    PullRef::from_url(&link.url).is_some_and(|named| {
                        key(&named.host, &named.repository, named.number) == target.key()
                    })
                })
            });
        let pull = before.map_or_else(
            || target.pull.clone(),
            |link| PullRef::new(link.host.clone(), link.repository.clone(), link.number),
        );
        let watched: Watched = (id.clone(), key(&pull.host, &pull.repository, pull.number));
        if !watching {
            let mut order = watches.order();
            let stopped = order.stopped_by.entry(watched.clone()).or_default();
            *stopped = turn.call.max(*stopped);
        }
        if watching && is_subagent(&shell) {
            return Err(text(
                "This thread is a subagent, so it cannot watch pull requests. Its parent thread owns the pull request: finish your task and report back instead.",
            ));
        }
        let was_watching = before.is_some_and(|link| link.watch.is_some());
        let mut result = target.shown();
        result["watching"] = json!(false);
        result["wasWatching"] = json!(was_watching);
        // A watch on one that ended could only tell that it ended, so this tells it now.
        let ended = |mut result: Value, state: &str| {
            result["state"] = json!(state);
            result["next"] = json!(format!(
                "This PR is already {state}, so there is nothing to watch. Report that and end your turn."
            ));
            Ok(result)
        };
        // One that was closed is read below, because it may be open again.
        if watching && before.and_then(state_of) == Some(PullRequestState::Merged) {
            return ended(result, "merged");
        }
        let mut checks = None;
        let mut pending = None;
        if watching && !was_watching {
            // A failed read is no reason not to watch: GitHub can answer again later.
            let read = self.mcp.host.pull_request(&target.pull).await;
            if let Ok(read) = read {
                match read.state {
                    State::Merged => return ended(result, "merged"),
                    State::Closed => return ended(result, "closed"),
                    State::Open => {}
                }
                pending = Some(read.checks_state == Some(ChecksState::Pending));
                checks = read.checks_state;
            }
        }
        let change = Change {
            watched,
            pull,
            watching,
            url: &target.url,
            until: input.until,
            pending,
            before,
        };
        let _one = watches.changing.lock().await;
        if !self.change_watch(&threads, &turn, &change).await? {
            checks = None;
        }
        let after = self.pulls_of(&id, WATCH).await?;
        let is_watching = links_of(&after)
            .iter()
            .any(|link| key_of(link) == change.watched.1 && link.watch.is_some());
        result["watching"] = json!(is_watching);
        if let Some(checks) = checks {
            result["checksState"] = json!(checks);
            if checks == ChecksState::Passing {
                result["next"] = json!(ALREADY_PASSED);
            }
        }
        let now = self.env().clock.now();
        let snoozed = after.snoozed_until.flatten().filter(|until| *until > now);
        if let Some(until) = snoozed.filter(|_| !watching) {
            result["snoozedUntil"] = json!(until);
            result["next"] = json!(format!(
                "This thread stays snoozed until {until}, so it is not back in the user's inbox. If you hand the work back, say the thread is snoozed rather than in their inbox."
            ));
        }
        Ok(result)
    }

    /// False when a later stop came first.
    async fn change_watch(
        &self,
        threads: &Threads,
        turn: &Turn<'_>,
        change: &Change<'_>,
    ) -> Result<bool, ToolError> {
        let watches = turn.watches;
        let (thread, _) = &change.watched;
        let mut body = json!({
            "type": "thread.pull-request.watch",
            "commandId": format!("server:mcp-pr-watch:{thread}:{}", uuid()),
            "threadId": thread,
            "host": change.pull.host,
            "repository": change.pull.repository,
            "number": change.pull.number,
            "watching": change.watching,
        });
        if change.watching {
            let order = watches.order();
            let stopped = order.stopped_by.get(&change.watched);
            if stopped.is_some_and(|stopped| *stopped > turn.call) {
                return Ok(false);
            }
            // The watch this call saw was ended by a stop that came before it: it starts anew.
            let seen = change.before.and_then(|link| link.watch.as_ref());
            let restarted = seen.filter(|seen| {
                order.stops.get(&change.watched).is_some_and(|stop| {
                    stop.call < turn.call
                        && stop.through >= turn.call
                        && stop.started_at == seen.started_at
                })
            });
            let ended = change.before.and_then(|link| link.ended_watch.as_ref());
            body["link"] = json!({ "url": change.url, "source": "agent" });
            body["expectedEndedWatch"] = json!(restarted.or(ended).map(|watch| &watch.started_at));
            if let Some(until) = change.until {
                body["until"] = json!(until);
            }
            if let Some(pending) = change.pending {
                body["checksPending"] = json!(pending);
            }
        }
        let done = threads.dispatch(command(body)?).await.map_err(|error| {
            tracing::warn!(%thread, %error, "{WATCH}");
            text(WATCH)
        })?;
        if change.watching || done.replayed {
            return Ok(true);
        }
        for stored in &done.stored_events {
            let Event::ThreadArchived(event) = &stored.event else {
                continue;
            };
            let links = event.payload.pull_requests.iter().flatten();
            let ended = links
                .filter(|link| key_of(link) == change.watched.1 && link.watch.is_none())
                .find_map(|link| link.ended_watch.as_ref());
            if let Some(ended) = ended {
                let mut order = watches.order();
                let stop = Stop {
                    call: turn.call,
                    through: order.last,
                    started_at: ended.started_at.clone(),
                };
                order.stops.insert(change.watched.clone(), stop);
            }
        }
        Ok(true)
    }
}

struct Change<'a> {
    watched: Watched,
    /// As the chat's link names it, else as it was asked for.
    pull: PullRef,
    watching: bool,
    url: &'a str,
    until: Option<PullRequestWatchUntil>,
    pending: Option<bool>,
    before: Option<&'a Link>,
}
