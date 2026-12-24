# vanish-github

What Vanish does with GitHub that an agent's own `gh` cannot. Every request is one `gh api`
process of the user's `gh`; the crate never reads or stores a token. Git is `vanish-git`.

## Waiting on a pull request

`PullApi`, `Target` and `ProjectRepository` are gone. The public functions:

```rust
use vanish_github::{GhProgram, GitHub, Error, Result};
use vanish_github::pull::{PullRef, PullRequest, Detail};
use vanish_github::model::{Check, CheckStatus, Mergeability, State}; // unchanged

PullRef::new(host, "owner/name", number)          // was Target::new
PullRef::from_url("https://host/o/n/pull/12")     // Option<PullRef>

GitHub::detail(&self, &PullRef) -> Result<Detail>             // was PullApi::detail
    // detail.pull_request.{state, title, url, mergeability, is_draft, head_sha, ..}
    // detail.checks: Vec<Check>                               (was found.checks)
GitHub::pull_request(&self, &PullRef) -> Result<PullRequest>  // state only, no check list
GitHub::pull_requests(&self, &[PullRef]) -> Vec<Result<PullRequest>>  // one request per 25
```

A clone of `GitHub` shares quota and pauses: `Error::is_rate_limited`, `Error::retry_at`. To poll
many, ask `pull_requests` and call `detail` only for those whose `fingerprint.status` changed.

## The rest

| Module | Covers |
| --- | --- |
| `api`, `gh`, `limits` | `gh api`, the 10% quota reserve, pauses, conditional REST requests |
| `pull`, `checks` | the state of pull requests in one batch, checks, new remarks, naming one for a tool call |
| `watch` | what a sweep reads (`plan_read`), what it tells the agent (`evaluate`), the message |
| `source` | a checkout's repository and a branch's pull request, for `StatusHost` |
| `branches` | the pull requests of several branches in one request |
| `checkout` | a chat from a pull request: in place or in a worktree |
| `clone` | looking up and cloning a repository, with progress, cancel and retry |

The reactors that tie this to chats are `vanish_core::pulls`. It calls `pull_requests` once per sweep
for every watched and linked pull request, `watch::plan_read`, then `detail`, `remarks` and
`watch::evaluate`; it keeps `WatchState` across restarts and `Seen` in memory.
`Error::ends_watch` says which failures count towards giving a watch up.

## Requests

One hour of watching ten pull requests (`tests/github.rs`): 30 batched GraphQL requests, 21 full
reads, 20 comment reads and 42 REST reads (those are conditional), 113 `gh` calls. The sweep also
carries the linked pull requests of all chats, which the TypeScript server read separately.

## Not here

- Pull request and issue pages, creating pull requests, publishing: agents use `gh` themselves.
- Tokens, direct HTTP, accounts other than `gh`'s active one per host.
- Project records and setup scripts: `CloneTracker::claim` comes before the core creates the
  project; `PreparedThread::run_setup_script` asks the core to run the script.

## Tests

`cargo test` uses `examples/fake_gh.rs` and needs `git` and `sh`; nothing goes to GitHub. Run
the whole package: a single test target does not build the fake. `fixtures/watch.json` is output of the TypeScript functions.

## Replaces

In `apps/server/src`: `orchestration-v2/pullRequestWatch.ts` and `planRead` of its reactor,
`project/ProjectCloneTracker.ts`, `project/gitCloneProgress.ts`, the clone and lookup parts of
`sourceControl/SourceControlRepositoryService.ts`, `preparePullRequestThread` and the branch
lookup of `git/GitManager.ts`, `pullRequest/pullRequestTarget.ts`; and the matching parts of
`packages/source-control-github/src/server/`.
