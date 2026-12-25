# vanish-github

What Vanish does with GitHub that an agent's own `gh` cannot. Every request is one `gh api`
process of the user's `gh`; the crate never reads or stores a token. Git is `vanish-git`.

## Waiting on a pull request

`GitHub::pull_requests` reads the state of many pull requests in few requests, `GitHub::detail` one
with its checks. To poll many, ask the first and call the second only for those whose
`fingerprint.status` changed. Clones of a `GitHub` share quota and pauses (`Error::is_rate_limited`,
`Error::retry_at`).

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
| `release` | the releases of a repository and their files, for updates of Vanish itself |

The reactors that tie this to chats are `vanish_core::pulls`; `watch` says what they call and in
which order.

## Not here

- Pull request and issue pages, creating pull requests, publishing: agents use `gh` themselves.
- Tokens, direct HTTP, accounts other than `gh`'s active one per host.
- Project records and setup scripts: `CloneTracker::claim` comes before the core creates the
  project; `PreparedThread::run_setup_script` asks the core to run the script.

## Tests

`cargo test` uses `examples/fake_gh.rs` and needs `git` and `sh`; nothing goes to GitHub. Run
the whole package: a single test target does not build the fake. `tests/github.rs` counts what an hour
of watching ten pull requests asks of GitHub.
