# vanish-github

Everything the server does with GitHub, through the user's own `gh` and its login. Every REST and
GraphQL request is one `gh api` process; the crate never reads or stores a token. Git is
`vanish-git`.

## What is here

| Module | Covers |
| --- | --- |
| `api`, `gh`, `limits`, `cache`, `flight` | requests, 10% quota reserve and pauses, batching, caches |
| `pr` | list, detail, activity, diff, checks, logs, reviews, actions, stacks, pickers, change breakdown, tool targets; events clients subscribe to |
| `issue` | list, detail, comments, templates, create, edit, state, reactions |
| `source` | a checkout's repository, a branch's pull request, open and check out one, PR template, look up, clone and publish repositories |
| `watch` | the pure rules and messages of pull request watches |

The caller supplies the repositories of the user's projects (`set_projects`). The reactors that tie
this to chats belong to the core; they call `PullRequests` (`summary`, `detail`, `activity`,
`checks`, `watch_fingerprint`, `thread_comments`, `stack`, `invalidate`) and `watch::evaluate`.

## Not here

- Accounts other than `gh`'s active one per host, saved tokens and GitHub App sign-in (and so the
  event streams that only the App had).
- The read cache on disk: after a restart the first screens ask GitHub again.
- Review guide, placing review comments on diff lines, linked threads, media fetch, the
  environment for agents' own `gh`, source control discovery for Settings, preparing a worktree
  from a pull request, project clone tracking.

## Requests

Measured by `tests/record.rs` on `cli/cli`: pull request list 2 (account id and search), again 0;
pull request page 3, its activity 3, diff 1, reopened 0; issue list, issue page and templates 1
each. Ten watched pull requests cost one request per two-minute sweep.

## Tests

`cargo test` uses `examples/fake_gh.rs` and needs `git` and `sh`. Run the whole package, or
`cargo build --examples` first: a single test target does not build the fake. `--ignored` runs
read-only reads of `cli/cli` (`live`) and records `fixtures/recorded.jsonl` again (`record`).
`fixtures/decoded.json`, `kinds.json` and `watch.json` are output of the TypeScript functions;
after recording again `decoded.json` has to be produced again from the new answers. The GraphQL
documents in `src/queries` are the strings the TypeScript client sends.

## Replaces

`packages/source-control-github/src/server/` (except sign-in, credentials, app access, events,
discovery, media fetch, agent environment), and in `apps/server/src`: `pullRequest/PullRequestService.ts`,
`pullRequestTarget.ts`, `pullRequestSyncKey.ts`, `pullRequestViewedFiles.ts`, `issue/IssueService.ts`,
`sourceControl/SourceControlRepositoryService.ts`, `orchestration-v2/pullRequestWatch.ts`, and the
GitHub parts of `git/GitManager.ts` and `project/gitCloneProgress.ts`.
