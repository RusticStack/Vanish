//! The pull requests of several branches, asked for together.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};
use tokio::sync::OwnedMutexGuard;
use vanish_git::status::ChangeRequestLookup;

use crate::error::Result;
use crate::pull::{self, PullRequest};
use crate::repo::Locator;
use crate::source::{BranchCheckout, Head, Lookup, SourceControl, of_head};
use crate::value::list;

/// Branch names in one request. Each costs GitHub about as much as a request of its own would.
const BATCH: usize = 10;

/// A branch and the checkout that knows where it was pushed to.
pub struct BranchOf<'a> {
    pub checkout: &'a BranchCheckout,
    pub branch: &'a str,
}

impl BranchOf<'_> {
    fn key(&self) -> (&Path, u64, &str) {
        (
            &self.checkout.cwd,
            self.checkout.selection.revision,
            self.branch,
        )
    }
}

/// The tracking of a branch, as git for-each-ref prints it.
#[derive(Debug, Default)]
struct Tracking {
    upstream: Option<String>,
    remote: Option<String>,
    default_branch: Option<String>,
}

fn tracking<'a>(printed: &'a str, primary: &str) -> (Option<String>, BTreeMap<&'a str, Tracking>) {
    let prefix = format!("refs/remotes/{primary}/");
    let head = format!("{prefix}HEAD");
    let mut default_branch = None;
    let mut branches = BTreeMap::new();
    for line in printed.lines() {
        let mut parts = line.split('\t');
        let Some(name) = parts.next() else { continue };
        let upstream = parts.next().unwrap_or_default();
        let symref = parts.next().unwrap_or_default();
        if name == head {
            default_branch = symref.strip_prefix(&prefix).map(str::to_owned);
        } else if let Some(branch) = name.strip_prefix("refs/heads/") {
            let remote = parts.next().filter(|name| !name.is_empty());
            let merge = parts
                .next()
                .and_then(|name| name.strip_prefix("refs/heads/"));
            let upstream = match (remote, merge) {
                (Some(remote), Some(merge)) if remote != "." => Some(format!("{remote}/{merge}")),
                _ if upstream.is_empty() => None,
                _ => Some(
                    upstream
                        .strip_prefix("refs/remotes/")
                        .or_else(|| upstream.strip_prefix("refs/heads/"))
                        .unwrap_or(upstream)
                        .to_owned(),
                ),
            };
            branches.insert(
                branch,
                Tracking {
                    upstream,
                    remote: remote.map(str::to_owned),
                    default_branch: None,
                },
            );
        }
    }
    (default_branch, branches)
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
        wanted: &[BranchOf<'_>],
        refresh: bool,
    ) -> Vec<Result<Option<PullRequest>>> {
        let mut first = BTreeMap::new();
        for (i, of) in wanted.iter().enumerate() {
            first.entry(of.key()).or_insert(i);
        }
        let mut inputs: Vec<_> = wanted.iter().map(|_| Tracking::default()).collect();
        let mut errors = BTreeMap::new();
        // One exact ref listing per checkout, even when several chats name its branches.
        let ordered: Vec<_> = first.values().copied().collect();
        for group in ordered.chunk_by(|&a, &b| {
            let (left, right) = (wanted[a].checkout, wanted[b].checkout);
            left.cwd == right.cwd && left.selection.revision == right.selection.revision
        }) {
            let checkout = wanted[group[0]].checkout;
            let primary = checkout.selection.primary.as_deref().unwrap_or("origin");
            let mut args = vec![
                "for-each-ref".to_owned(),
                "--format=%(refname)\t%(upstream)\t%(symref)\t%(upstream:remotename)\t%(upstream:remoteref)".to_owned(),
                format!("refs/remotes/{primary}/HEAD"),
            ];
            args.extend(
                group
                    .iter()
                    .map(|&i| format!("refs/heads/{}", wanted[i].branch)),
            );
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            let printed = match self.checked_git(&checkout.cwd, &args, false).await {
                Ok(printed) => printed,
                Err(error) => {
                    for &i in group {
                        errors.insert(i, error.clone());
                    }
                    continue;
                }
            };
            let (default, mut branches) = tracking(&printed, primary);
            for &i in group {
                // A prefix like feature can also match feature/child.
                inputs[i] = branches.remove(wanted[i].branch).unwrap_or_default();
                inputs[i].default_branch = default.clone();
            }
        }
        let lookup_of = |i: usize| ChangeRequestLookup {
            branch: wanted[i].branch,
            upstream_ref: inputs[i].upstream.as_deref(),
            default_branch: inputs[i].default_branch.as_deref(),
            is_default_branch: inputs[i].default_branch.as_deref() == Some(wanted[i].branch),
            refresh_missing: refresh,
        };
        // Two overlapping batches can ask for the same branches in opposite order.
        // Lock each once, always in (checkout, branch) order, through the request.
        let mut slots: Vec<Option<OwnedMutexGuard<Lookup>>> = wanted.iter().map(|_| None).collect();
        for &i in &ordered {
            if !errors.contains_key(&i) {
                let checkout = wanted[i].checkout;
                slots[i] = Some(
                    self.slot(
                        &checkout.cwd,
                        &lookup_of(i),
                        checkout.selection.revision,
                        inputs[i].remote.as_deref(),
                    )
                    .lock_owned()
                    .await,
                );
            }
        }
        let mut heads: Vec<Option<Head>> = Vec::new();
        let mut asked = Vec::new();
        for (i, of) in wanted.iter().enumerate() {
            let Some(slot) = &mut slots[i] else {
                heads.push(None);
                continue;
            };
            let input = lookup_of(i);
            let mut head = None;
            if !slot.is_fresh(&input) {
                match self
                    .asked_head(of.checkout, &input, inputs[i].remote.as_deref())
                    .await
                {
                    None => slot.take_in(Ok(None), of.branch),
                    Some(found) => {
                        asked.extend(found.names.iter().map(|name| Asked {
                            of: i,
                            repository: of.checkout.repository.clone(),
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
                slot.take_in(answer.map(|found| of_head(found, head)), wanted[i].branch);
            }
        }
        (0..wanted.len())
            .map(|i| {
                let first = first[&wanted[i].key()];
                if let Some(error) = errors.get(&first) {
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
        let (default, branches) = tracking(
            "refs/heads/feature\trefs/remotes/origin/feature\t\torigin\trefs/heads/feature\nrefs/remotes/origin/HEAD\t\trefs/remotes/origin/main\t\t\nrefs/heads/bare\t\t\t\t\n",
            "origin",
        );
        assert_eq!(
            branches["feature"].upstream.as_deref(),
            Some("origin/feature")
        );
        assert_eq!(branches["feature"].remote.as_deref(), Some("origin"));
        assert_eq!(default.as_deref(), Some("main"));
        assert!(branches["bare"].upstream.is_none());
    }
}
