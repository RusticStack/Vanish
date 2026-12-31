//! Dispatch an already identified repository. A URL may request an instance,
//! but only a local CLI account may authorize it.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value;

use crate::model::{Comment, State};
use crate::pull::{Detail, PullRef, PullRequest};
use crate::watch::is_from_others;
use crate::{Error, GitHub, Gitea, Result, repo};

#[derive(Debug, Clone)]
pub struct Providers {
    pub(crate) github: GitHub,
    pub(crate) gitea: Gitea,
}

/// GitHub reports the check counters in its batch. Gitea reports them only
/// when asked separately, so a watcher can reuse that reading.
pub struct Reading {
    pub pull: PullRequest,
    pub detail: Option<Detail>,
    /// A complete Gitea comment read can serve both snoozes and watches.
    /// A failed one leaves the status valid and the unread cursor untouched.
    pub remarks: Option<Result<Vec<Comment>>>,
}

impl From<GitHub> for Providers {
    fn from(github: GitHub) -> Self {
        Self::new(github, Gitea::default())
    }
}

impl Providers {
    /// A link in a message can use only a known, active Gitea account.
    pub async fn gitea_signed_in(&self, host: &str) -> bool {
        self.gitea.signed_in(host).await
    }

    #[must_use]
    pub fn new(github: GitHub, gitea: Gitea) -> Self {
        Self { github, gitea }
    }

    pub async fn pull_request(&self, reference: &PullRef) -> Result<PullRequest> {
        if reference.is_gitea() {
            self.gitea.pull_request(reference).await
        } else {
            self.github.pull_request(reference).await
        }
    }

    pub async fn detail(&self, reference: &PullRef) -> Result<Detail> {
        if reference.is_gitea() {
            self.gitea.detail(reference).await
        } else {
            self.github.detail(reference).await
        }
    }

    pub async fn remarks(&self, reference: &PullRef) -> Result<Vec<Comment>> {
        if reference.is_gitea() {
            self.gitea.remarks(reference).await
        } else {
            self.github.remarks(reference).await
        }
    }

    pub async fn subject(&self, reference: &PullRef) -> Result<(String, String)> {
        if reference.is_gitea() {
            self.gitea.subject(reference).await
        } else if reference.host == "github.com" {
            self.github.subject(reference).await
        } else {
            Err(Error::failed(
                "Message links can only use a known instance.",
            ))
        }
    }

    pub(crate) async fn repository(&self, host: &str, slug: &str) -> Result<Value> {
        if repo::is_gitea(host) {
            self.gitea.repository(host, slug).await
        } else {
            self.github
                .get(host, &format!("repos/{}", repo::encode_path(slug)))
                .await
        }
    }

    pub async fn states(
        &self,
        refs: &[PullRef],
        with_remarks: &HashSet<PullRef>,
        with_checks: &HashSet<PullRef>,
    ) -> Vec<Result<Reading>> {
        let mut out: Vec<Result<Reading>> = refs
            .iter()
            .map(|_| Err(Error::PullRequestMissing))
            .collect();
        let mut github = Vec::new();
        let mut grouped: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
        let mut active = tokio::task::JoinSet::new();
        for (i, reference) in refs.iter().enumerate() {
            if reference.is_gitea() && with_checks.contains(reference) {
                let providers = self.clone();
                let remarks = with_remarks.contains(reference);
                let reference = reference.clone();
                active
                    .spawn(async move { (i, providers.checked_gitea(&reference, remarks).await) });
            } else if reference.is_gitea() {
                grouped
                    .entry((&reference.host, &reference.repository))
                    .or_default()
                    .push(i);
            } else {
                github.push(i);
            }
        }
        let requested: Vec<_> = github.iter().map(|&i| refs[i].clone()).collect();
        let answers = self
            .github
            .pull_requests_with_remarks(&requested, with_remarks)
            .await;
        for (i, result) in github.into_iter().zip(answers) {
            out[i] = result.map(|pull| Reading {
                pull,
                detail: None,
                remarks: None,
            });
        }
        for ((host, slug), indexes) in grouped {
            let recent = self.gitea.list(host, slug, None).await;
            for index in indexes {
                let reference = &refs[index];
                let pull = match &recent {
                    Err(error) => Err(error.clone()),
                    Ok(found) => match found.iter().find(|row| row.number == reference.number) {
                        Some(row) => Ok(row.clone()),
                        // An older request can be outside the first page.
                        None => self.gitea.pull_request(reference).await,
                    },
                };
                out[index] = match pull {
                    Ok(pull) => Ok(self
                        .gitea_reading(reference, pull, None, with_remarks.contains(reference))
                        .await),
                    Err(error) => Err(error),
                };
            }
        }
        while let Some(answer) = active.join_next().await {
            if let Ok((index, result)) = answer {
                out[index] = result;
            }
        }
        out
    }

    /// The list has neither reviews nor checks, so a known active reference needs only detail.
    pub async fn checked_gitea(&self, reference: &PullRef, remarks: bool) -> Result<Reading> {
        let detail = self.gitea.detail(reference).await?;
        Ok(self
            .gitea_reading(
                reference,
                detail.pull_request.clone(),
                Some(detail),
                remarks,
            )
            .await)
    }

    async fn gitea_reading(
        &self,
        reference: &PullRef,
        mut pull: PullRequest,
        detail: Option<Detail>,
        remarks: bool,
    ) -> Reading {
        let remarks = if remarks && pull.state == State::Open {
            let read = async {
                let viewer = self.gitea.account(&reference.host).await?;
                let rows = self.gitea.remarks(reference).await?;
                pull.remarks = rows
                    .iter()
                    .filter(|remark| is_from_others(remark, Some(&viewer)))
                    .cloned()
                    .collect();
                Ok(rows)
            };
            Some(read.await)
        } else {
            None
        };
        Reading {
            pull,
            detail,
            remarks,
        }
    }
}
