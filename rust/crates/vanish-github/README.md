# vanish-github

The server reads GitHub through the user's `gh` and Gitea through the user's `gt`. Each CLI keeps
its own credentials. Git itself is in `vanish-git`.

## Choosing the site

`SourceControl` uses the clone's chosen primary. With no choice, a recognized Gitea `origin` takes
precedence over a second GitHub remote. A GitHub host is a name. A Gitea instance includes the
scheme, port and case-sensitive base path. Use `vanish_contracts::pull` to read and build page URLs.

Only an active account with a credential in `gt auth status` can authorize a Gitea request.
An SSH alias comes from `gt` for a known instance. A message link cannot authorize a host.
Discovery in Settings asks afresh. Other callers share the result for up to 30 seconds, with
no timer. The CLI's diagnostics stay out of messages, logs and stored errors.

## Waiting on a pull request

`Providers::states` batches GitHub pull requests in groups of 25. Clones of a `GitHub` share
quota and pauses (`Error::is_rate_limited`, `Error::retry_at`). Gitea reads a list per instance
and repository with `gt pr list`. Ask for checks and remarks only where needed. A pending
`gt pr checks` can return usable JSON with exit code 8.

## The rest

| Module | Covers |
| --- | --- |
| `api`, `gh`, `limits` | `gh api`, the 10% quota reserve, pauses, conditional REST requests |
| `providers`, `gitea` | route by site, discover signed-in instances, read Gitea through `gt` |
| `pull`, `checks` | the state of pull requests in one batch, checks, new remarks, naming one for a tool call |
| `watch` | what a sweep reads (`plan_read`), what it tells the agent (`evaluate`), the message |
| `source` | a checkout's repository and a branch's pull request, for `StatusHost` |
| `branches` | the pull requests of several branches in one request |
| `checkout` | a chat from a pull request: in place or in a worktree |
| `clone` | looking up and cloning a repository, with progress, cancel and retry |

The reactors that tie this to chats are `vanish_core::pulls`; `watch` says what they call and in
which order.

## Not here

- Pull request and issue pages, creating pull requests, publishing. Agents use `gh` or `gt` themselves.
- Tokens, direct HTTP, accounts other than the CLI's active one per site.
- Project records and setup scripts: `CloneTracker::claim` comes before the core creates the
  project; `PreparedThread::run_setup_script` asks the core to run the script.

## Tests

The tests use `examples/fake_gh.rs`, `examples/fake_gt.rs`, `git` and `sh`. Build the examples
before running a single test target. `tests/github.rs` counts what an hour of watching ten
pull requests asks of GitHub.
