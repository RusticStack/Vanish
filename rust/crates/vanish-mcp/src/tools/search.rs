//! `vanish_thread_list` and `vanish_thread_search`: finding a chat.

use serde::Deserialize;
use serde_json::{Value, json};
use vanish_contracts::{
    OrchestrationV2AppThreadSettledOverride as Settled, OrchestrationV2ThreadShell as Shell,
    OrchestratorMcpFailureCode as Code, OrchestratorMcpThreadListInput,
    OrchestratorMcpThreadListResult, ProjectId, ThreadId, ThreadPullRequestLink,
};
use vanish_core::read;
use vanish_core::store::reads;

use super::read::{MAX_BYTES, is_snoozed, json_bytes, status};
use super::{Answer, answer};
use crate::caller::Call;
use crate::error::{Failure, ToolError};
use crate::text::fold;

const PAGE: u64 = 10;
const MATCHES: usize = 50;
/// A shorter word must start a word: "ci" is not in "special".
const ANYWHERE_LENGTH: usize = 4;

/// The rows of a page that fit, the first one always.
fn fitting(result: &OrchestratorMcpThreadListResult) -> usize {
    let mut empty = result.clone();
    empty.threads.clear();
    empty.next_cursor = Some(result.total);
    let mut bytes = json_bytes(&empty);
    let mut count = 0;
    for row in &result.threads {
        bytes += json_bytes(row) + usize::from(count > 0);
        if count > 0 && bytes > MAX_BYTES {
            break;
        }
        count += 1;
    }
    count
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchInput {
    query: String,
    limit: Option<usize>,
    project_id: Option<ProjectId>,
}

/// How well a chat's own data matches, best first.
#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Match {
    WholeTitle,
    Title,
    Elsewhere,
}

fn has_word(text: &str, word: &str) -> bool {
    let anywhere = word.chars().count() >= ANYWHERE_LENGTH;
    text.match_indices(word).any(|(at, _)| {
        let before = text.get(..at).and_then(|before| before.chars().next_back());
        let opens = word.chars().next().is_some_and(char::is_alphanumeric);
        anywhere || !opens || !before.is_some_and(char::is_alphanumeric)
    })
}

fn pull_words(link: &ThreadPullRequestLink) -> String {
    let title = link.snapshot.as_ref().map(|known| known.title.as_str());
    format!(
        "#{} {}#{} {} {}",
        link.number,
        link.repository,
        link.number,
        link.url,
        title.unwrap_or_default()
    )
}

/// Every word of the query must be in what the chat is called or belongs to.
fn matches(shell: &Shell, project: &str, query: &str) -> Option<Match> {
    let title = fold(&shell.title);
    let words: Vec<&str> = query.split_whitespace().collect();
    if title == query {
        return Some(Match::WholeTitle);
    }
    if words.iter().all(|word| has_word(&title, word)) {
        return Some(Match::Title);
    }
    let mut all = format!(
        "{} {} {} {project}",
        shell.title,
        shell.branch.as_deref().unwrap_or_default(),
        shell.id
    );
    for link in shell.pull_requests.iter().flatten() {
        all.push(' ');
        all.push_str(&pull_words(link));
    }
    for link in [&shell.linked_pull_request, &shell.branch_pull_request] {
        if let Some(Some(link)) = link {
            all.push_str(&format!(
                " #{} {}#{} {}",
                link.number, link.repository, link.number, link.url
            ));
        }
    }
    let all = fold(&all);
    words
        .iter()
        .all(|word| has_word(&all, word))
        .then_some(Match::Elsewhere)
}

impl Call<'_> {
    pub(super) async fn list_threads(
        &self,
        input: OrchestratorMcpThreadListInput,
    ) -> Result<OrchestratorMcpThreadListResult, Failure> {
        let caller = self.reads().await?;
        let project = match (input.all_projects, &input.project_id) {
            (Some(true), _) => None,
            (_, None) if caller.chat().is_none() => {
                return Err(Failure::new(
                    Code::TargetRequired,
                    "Pass projectId, or allProjects: true for every project. This MCP client is not running inside a Vanish thread.",
                ));
            }
            (_, asked) => Some(self.project(&caller, asked.as_ref())?),
        };
        if let (Some(project), Some(_)) = (&project, &input.project_id) {
            self.require_project(project).await?;
        }
        let archived = input.archived == Some(true);
        let subagents = input.include_subagents != Some(false);
        // Programs that fill every field send an empty list, which is no filter.
        let statuses = input.statuses.filter(|statuses| !statuses.is_empty());
        let launched = match &input.client_request_id {
            Some(key) => {
                let id = self.keys(Some(key)).launch()?;
                Some(crate::ids::made(ThreadId::new(id.as_str()))?)
            }
            None => None,
        };
        let whole = |number: u64| usize::try_from(number).unwrap_or(usize::MAX);
        let cursor = whole(input.cursor.unwrap_or_default());
        let limit = whole(input.limit.unwrap_or(PAGE));
        let unfiltered = !archived
            && subagents
            && launched.is_none()
            && input.title_contains.is_none()
            && input.settled.is_none()
            && statuses.is_none()
            && input.snoozed.is_none();
        let now = self.env().clock.now();
        let title = input.title_contains.as_deref().map(fold);
        let (settled, snoozed, of) = (input.settled, input.snoozed, project.clone());
        let page = self.read(move |conn| {
            if unfiltered {
                return read::active_threads(conn, of.as_ref(), cursor, limit);
            }
            let mut found =
                read::list_threads(conn, of.as_ref(), launched.as_ref(), subagents, archived)?;
            found.retain(|shell| {
                let is_settled = shell.settled_override == Some(Settled::Settled);
                settled.is_none_or(|wanted| wanted == is_settled)
                    && snoozed.is_none_or(|wanted| wanted == is_snoozed(shell, now))
                    && title
                        .as_ref()
                        .is_none_or(|part| fold(&shell.title).contains(part))
                    && statuses.as_ref().is_none_or(|wanted| {
                        wanted.iter().any(|known| known.as_str() == status(shell))
                    })
            });
            let total = found.len();
            Ok((found.into_iter().skip(cursor).take(limit).collect(), total))
        });
        let (page, total) = page.await?;
        let rows: Result<Vec<_>, Failure> = page
            .iter()
            .map(|shell| self.list_item(shell, now))
            .collect();
        let mut result = OrchestratorMcpThreadListResult {
            project_id: project,
            current_thread_id: self.own_id().cloned(),
            threads: rows?,
            next_cursor: None,
            total: total as u64,
        };
        // A page cut for its size goes on with the first chat left out.
        let kept = fitting(&result);
        result.threads.truncate(kept);
        let next = cursor.saturating_add(kept);
        result.next_cursor = (kept > 0 && next < total).then_some(next as u64);
        Ok(result)
    }

    pub(super) async fn search_threads(&self, input: SearchInput) -> Answer {
        if input.query.trim().encode_utf16().count() < 2 {
            return Err(ToolError::Arguments(format!(
                "Invalid parameters for tool '{}': Expected a value with a length of at least 2\n  at [\"query\"]",
                self.tool.name
            )));
        }
        let caller = self.reads().await?;
        // A program from outside has no project of its own and searches all.
        let project = input.project_id.as_ref().or(caller.project_id()).cloned();
        let limit = input.limit.unwrap_or(MATCHES);
        let found = self.read(move |conn| {
            let shells = read::list_threads(conn, project.as_ref(), None, false, false)?;
            let records = match &project {
                Some(project) => reads::project(conn, project)?.into_iter().collect(),
                None => reads::projects(conn)?,
            };
            let name = |shell: &Shell| {
                let record = records
                    .iter()
                    .find(|record| record.project_id == shell.project_id);
                record.map_or("", |record| record.title.as_str())
            };
            let query = fold(input.query.trim());
            let mut titles: Vec<(Match, &Shell)> = shells
                .iter()
                .filter_map(|shell| Some((matches(shell, name(shell), &query)?, shell)))
                .collect();
            // Inside one kind the last changed stays first.
            titles.sort_by_key(|(kind, _)| *kind);
            let said = read::search_threads(
                conn,
                &input.query,
                MATCHES,
                project.as_ref().map(std::slice::from_ref),
            )?;
            let messages: Vec<Value> = said
                .matches
                .iter()
                .filter(|hit| !titles.iter().any(|(_, shell)| shell.id == hit.thread_id))
                .filter_map(|hit| {
                    let shell = shells.iter().find(|shell| shell.id == hit.thread_id)?;
                    Some(json!({
                        "threadId": hit.thread_id,
                        "projectId": hit.project_id,
                        "title": shell.title,
                        "source": hit.source,
                        "snippet": hit.snippet,
                        "messageCreatedAt": hit.message_created_at,
                    }))
                })
                .collect();
            // Titles come first, but a fifth of the rows stays for messages.
            let kept = limit - messages.len().min(limit / 5);
            let titles = titles.into_iter().take(kept).map(|(_, shell)| {
                json!({
                    "threadId": shell.id,
                    "projectId": shell.project_id,
                    "title": shell.title,
                    "source": "title",
                })
            });
            Ok(titles.chain(messages).take(limit).collect::<Vec<Value>>())
        });
        let mut found = found.await.map_err(ToolError::from)?;
        for hit in &mut found {
            let read = |name: &str| hit.get(name).and_then(Value::as_str).unwrap_or_default();
            let id: ThreadId = crate::ids::made(ThreadId::new(read("threadId")))?;
            let link = self.link(&id, read("title"));
            hit["link"] = json!(link);
        }
        answer(json!({ "currentThreadId": self.own_id(), "matches": found }))
    }
}

#[cfg(test)]
mod tests {
    use super::has_word;

    #[test]
    fn a_short_word_starts_a_word() {
        assert!(has_word("fix ci runs", "ci"));
        assert!(!has_word("special", "ci"));
        assert!(has_word("special", "ecia"));
        assert!(has_word("see #12", "#1"));
        assert!(!has_word("", "ci"));
    }
}
