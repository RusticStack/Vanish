# vanish-git

The server's git layer, run through the user's `git` executable.

## What it covers

| Module | Contents |
| --- | --- |
| `git` | The one runner for git processes: environment, process limits, timeouts, output caps, cancellation, error classes |
| `repo` | Repository detection, file listing, remotes, ignored paths, init |
| `checkpoint` | Capture, restore, diff, copy and delete of checkpoints in `refs/vanish/…`; paths a turn itself wrote |
| `status`, `broadcaster` | Local and remote status, background upstream fetch, subscriber streams |
| `refs`, `branches`, `sync`, `worktree` (`GitDriver`) | Branch list, create and switch, fetch, pull, worktree create and remove |
| `commit`, `push`, `hooks`, `review` (`CommitDriver`) | Commit, push, hook approval and progress, review diffs |
| `stacked` | The commit and push steps of the stacked action |
| `checkout_guard` | Whether another thread is busy in a checkout (the pure part) |

The caller provides the traits `status::StatusHost`, `stacked::StackedHost` (commit message text among
others) and `review::BaseBranches`. Give `GitDriver::with_refs_generations` the status service's
generations, and call `Status::invalidate_repository` and the status invalidations after changing a
repository.

## TypeScript it replaces (under `apps/server/src`)

`vcs/`: `GitVcsDriver.ts`, `GitVcsDriverCore.ts`, `VcsStatusBroadcaster.ts`, `VcsProcess.ts` (for
git), `checkpointCaptureIndex.ts`, `gitIndexStat.ts` (what capture uses), `binaryFormatDiff.ts`,
`VcsAutomaticFetchInterval.ts`, `worktreeRemoval.ts`, `removeEmptyDirectory.ts`.
`git/`: `remoteRefs.ts`, `sharedCheckoutGuard.ts` (pure part), and the status, ref, worktree, commit and
push parts of `GitManager.ts` and `GitWorkflowService.ts`.
`checkpointing/`: `CheckpointStore.ts`, `Diffs.ts`.

## Missing or different

- No pull request or GitHub API work, no VCS registry or project config (git is the only kind).
- macOS paths are left out: clone-copied worktree checkouts, precomposed names, `F_FULLFSYNC`.
- No Linux cache of index copies for status or review diffs.
- Metrics and telemetry are not ported.
- A non-UTF-8 path in status is shown lossily.
- On Windows, the capture index cache identifies a file by creation time, not inode. The cache is private.
- The `GitDriver` operations are cancelled through their token; dropping the future skips their cleanup.
  Checkpoint capture and restore clean up either way.
- `GitDriver`, `CommitDriver` and `status` each have their own small command wrapper over `git::Git`.
  They should become one.

## Tests

Most tests run the TypeScript original under Node (`tests/oracle/`) and this crate on identical temporary
repositories, then compare the answers and the resulting files, index and refs. They skip when
`apps/server/node_modules` is absent (`VANISH_TS_SERVER` points elsewhere). The full suite starts many
thousands of git processes and takes the better part of an hour on Windows;
`VANISH_SCENARIO=a,b cargo test --test differential` runs some checkpoint scenarios only.

Status cost: `cargo test --release --test status_bench -- --ignored --nocapture`.

Not exercised: Linux, symlinks (they need a privilege on Windows), git-annex, reftable.
