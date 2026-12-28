//! The pull requests of several branches, asked for together.

use std::collections::BTreeMap;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use vanish_git::homes;

use serde_json::{Map, Value};
use tokio::sync::OwnedMutexGuard;
use vanish_git::status::ChangeRequestLookup;

use crate::error::Result;
use crate::pull::{self, PullRequest};
use crate::repo::Locator;
use crate::source::{Head, Lookup, SourceControl, of_head};
use crate::value::list;

/// Branch names in one request. Each costs GitHub about as much as a request of its own would.
const BATCH: usize = 10;

/// A branch and the checkout that knows where it was pushed to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BranchOf {
    pub cwd: PathBuf,
    pub branch: String,
}

/// The tracking of a branch, as `git for-each-ref` prints it.
#[derive(Debug, Default)]
struct Tracking {
    upstream: Option<String>,
    default_branch: Option<String>,
}

fn tracking(printed: &str, primary: &str) -> Tracking {
    let prefix = format!("refs/remotes/{primary}/");
    let head = format!("{prefix}HEAD");
    let short = |name: &str| {
        let short = name
            .strip_prefix("refs/remotes/")
            .or_else(|| name.strip_prefix("refs/heads/"))
            .unwrap_or(name);
        (!short.is_empty()).then(|| short.to_owned())
    };
    let mut tracking = Tracking::default();
    for line in printed.lines() {
        let mut parts = line.split(' ');
        let (name, upstream, symref) = (parts.next(), parts.next(), parts.next());
        if name == Some(head.as_str()) {
            tracking.default_branch = symref
                .and_then(|name| name.strip_prefix(&prefix))
                .map(str::to_owned);
        } else {
            tracking.upstream = upstream.and_then(short);
        }
    }
    tracking
}

/// A head name to ask one repository for.
struct Asked {
    of: usize,
    repository: Locator,
    name: String,
}

fn query(asked: &[&Asked]) -> (String, Value) {
    let mut declared = String::new();
    let mut fields = String::new();
    let mut variables = Map::new();
    for (i, asked) in asked.iter().enumerate() {
        declared.push_str(&format!("$o{i}:String!$n{i}:String!$h{i}:String!"));
        fields.push_str(&format!(
            "b{i}:repository(owner:$o{i} name:$n{i}){{pullRequests(headRefName:$h{i} first:100 orderBy:{{field:CREATED_AT direction:DESC}}){{nodes{{...Pull}}}}}}"
        ));
        variables.insert(format!("o{i}"), asked.repository.owner.clone().into());
        variables.insert(format!("n{i}"), asked.repository.name.clone().into());
        variables.insert(format!("h{i}"), asked.name.clone().into());
    }
    (
        format!("query({declared}){{{fields}}}{}", pull::FIELDS),
        Value::Object(variables),
    )
}

impl SourceControl {
    /// The pull request of each branch: the open one, or the most recently updated one. An error
    /// means that nobody knows now, not that there is none. `refresh` asks again where the last
    /// answer was that there is none.
    pub async fn branch_pull_requests(
        &self,
        wanted: &[BranchOf],
        refresh: bool,
    ) -> Vec<Result<Option<PullRequest>>> {
        let mut first = BTreeMap::new();
        for (i, of) in wanted.iter().enumerate() {
            first.entry(of).or_insert(i);
        }
        let mut inputs: Vec<_> = wanted.iter().map(|_| Tracking::default()).collect();
        let mut selections = BTreeMap::new();
        for (&of, &i) in &first {
            if !selections.contains_key(&of.cwd) {
                let selection =
                    homes::branch_selection(&self.git, &of.cwd, &CancellationToken::new())
                        .await
                        .map_err(|error| crate::Error::failed(error.to_string()));
                selections.insert(of.cwd.clone(), selection);
            }
            let primary = selections[&of.cwd]
                .as_ref()
                .ok()
                .and_then(|selection| selection.primary.as_deref())
                .unwrap_or("origin");
            let printed = self
                .read_git(
                    &of.cwd,
                    &[
                        "for-each-ref",
                        "--format=%(refname) %(upstream) %(symref)",
                        &format!("refs/heads/{}", of.branch),
                        &format!("refs/remotes/{primary}/HEAD"),
                    ],
                )
                .await;
            inputs[i] = tracking(&printed, primary);
        }
        let lookup_of = |i: usize| ChangeRequestLookup {
            branch: &wanted[i].branch,
            upstream_ref: inputs[i].upstream.as_deref(),
            default_branch: inputs[i].default_branch.as_deref(),
            is_default_branch: inputs[i].default_branch.as_deref() == Some(&wanted[i].branch),
            refresh_missing: refresh,
        };
        // Two overlapping batches can ask for the same branches in opposite order.
        // Lock each once, always in (checkout, branch) order, through the request.
        let mut slots: Vec<Option<OwnedMutexGuard<Lookup>>> = wanted.iter().map(|_| None).collect();
        for (&of, &i) in &first {
            if let Ok(selection) = &selections[&of.cwd] {
                slots[i] = Some(
                    self.slot(&of.cwd, &lookup_of(i), selection.revision)
                        .lock_owned()
                        .await,
                );
            }
        }
        let mut heads: Vec<Option<Head>> = Vec::new();
        let mut asked = Vec::new();
        for (i, of) in wanted.iter().enumerate() {
            let (Some(slot), Ok(selection)) = (&mut slots[i], &selections[&of.cwd]) else {
                heads.push(None);
                continue;
            };
            let input = lookup_of(i);
            let mut head = None;
            if !slot.is_fresh(&input) {
                match self
                    .asked_head(&of.cwd, &input, selection.primary.as_deref())
                    .await
                {
                    None => slot.take_in(Ok(None), &of.branch),
                    Some((found, repository)) => {
                        asked.extend(found.names.iter().map(|name| Asked {
                            of: i,
                            repository: repository.clone(),
                            name: name.clone(),
                        }));
                        head = Some(found);
                    }
                }
            }
            heads.push(head);
        }
        let mut answers: Vec<Result<Vec<PullRequest>>> =
            wanted.iter().map(|_| Ok(Vec::new())).collect();
        let mut hosts: Vec<&str> = asked.iter().map(|a| a.repository.host.as_str()).collect();
        hosts.sort_unstable();
        hosts.dedup();
        for host in hosts {
            let of_host: Vec<&Asked> = asked
                .iter()
                .filter(|asked| asked.repository.host == host)
                .collect();
            if crate::repo::is_gitea(host) {
                let mut repos = BTreeMap::<String, Vec<&Asked>>::new();
                for item in of_host {
                    repos
                        .entry(item.repository.name_with_owner())
                        .or_default()
                        .push(item);
                }
                for (slug, group) in repos {
                    let result = self.providers.gitea.list(host, &slug, None).await;
                    for item in group {
                        let answer = &mut answers[item.of];
                        match (&result, answer.as_mut()) {
                            (Err(error), _) => *answer = Err(error.clone()),
                            (Ok(rows), Ok(found)) => {
                                // An old open pull request may fall off the recent page.
                                if rows.len() == 50
                                    && !rows.iter().any(|pull| {
                                        pull.head_branch == item.name
                                            && pull.state == crate::model::State::Open
                                    })
                                {
                                    match self.heads(&item.repository, &item.name).await {
                                        Ok(other) => found.extend(other),
                                        Err(error) => *answer = Err(error),
                                    }
                                } else {
                                    found.extend(
                                        rows.iter()
                                            .filter(|pull| pull.head_branch == item.name)
                                            .cloned(),
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                }
                continue;
            }
            for batch in of_host.chunks(BATCH) {
                self.ask(host, batch, &mut answers).await;
            }
        }
        for (i, answer) in answers.into_iter().enumerate() {
            if let (Some(slot), Some(head)) = (&mut slots[i], &heads[i]) {
                slot.take_in(answer.map(|found| of_head(found, head)), &wanted[i].branch);
            }
        }
        (0..wanted.len())
            .map(|i| {
                let first = first[&wanted[i]];
                if let Err(error) = &selections[&wanted[i].cwd] {
                    return Err(error.clone());
                }
                match &slots[first] {
                    Some(slot) => slot.answer(&lookup_of(first)),
                    None => Ok(None),
                }
            })
            .collect()
    }

    async fn ask(&self, host: &str, batch: &[&Asked], answers: &mut [Result<Vec<PullRequest>>]) {
        let (text, variables) = query(batch);
        let result = self.providers.github.graphql(host, &text, variables).await;
        for (i, asked) in batch.iter().enumerate() {
            let alias = format!("b{i}");
            let answer = &mut answers[asked.of];
            let (data, errors) = match &result {
                Ok(result) => result,
                Err(error) => {
                    *answer = Err(error.clone());
                    continue;
                }
            };
            let repository = data.get(&alias).filter(|found| !found.is_null());
            match (repository, answer.as_mut()) {
                (Some(repository), Ok(found)) => {
                    let name = asked.repository.name_with_owner();
                    found.extend(
                        list(&repository["pullRequests"], "nodes")
                            .map(|raw| pull::decode(host, &name, raw)),
                    );
                }
                (None, _) => {
                    let own: Vec<_> = errors
                        .iter()
                        .filter(|error| error.path.first().is_some_and(|at| *at == *alias))
                        .cloned()
                        .collect();
                    *answer = Err(crate::api::answer_error(
                        host,
                        if own.is_empty() { errors } else { &own },
                    ));
                }
                (Some(_), Err(_)) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tracking;

    #[test]
    fn reads_the_upstream_and_the_default_branch() {
        let found = tracking(
            "refs/heads/feature refs/remotes/origin/feature \nrefs/remotes/origin/HEAD  refs/remotes/origin/main\n",
            "origin",
        );
        assert_eq!(found.upstream.as_deref(), Some("origin/feature"));
        assert_eq!(found.default_branch.as_deref(), Some("main"));
        let bare = tracking("refs/heads/feature  \n", "origin");
        assert!(bare.upstream.is_none() && bare.default_branch.is_none());
    }
}
