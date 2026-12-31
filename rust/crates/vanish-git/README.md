# vanish-git

The server's git layer, run through the user's `git` executable.

## What it covers

| Module | Contents |
| --- | --- |
| `git` | The one runner for git processes: environment, process limits, timeouts, output caps, cancellation, error classes |
| `repo` | Repository detection, ignored paths, init |
| `homes`, `mirrors` | Clone-wide choice of remotes, branch comparison and saving a mirror tip |
| `lfs` | Pointer counts, transfer addresses, confirmation and Git LFS errors |
| `checkpoint` | Capture, restore, diff, copy and delete of checkpoints in `refs/vanish/…`; paths a turn itself wrote |
| `status`, `broadcaster` | Local and remote status, background upstream fetch, subscriber streams |
| `refs`, `branches`, `sync`, `worktree`, `hooks` (`GitDriver`) | Branch list, create and switch, fetch, pull, worktree create and remove, with or without hooks |
| `commit`, `push`, `review` (`CommitDriver`) | Commit, push, progress of hooks, review diffs |
| `stacked` | Commit and push as one action, with progress |
| `moves` | A chat's git work as one bundle for another computer, and the worktree made from it there |
| `checkout_guard` | Whether another thread is busy in a checkout (the pure part) |

The caller provides the traits `status::StatusHost`, `stacked::StackedHost` (commit message text among
others) and `review::BaseBranches`. Give `GitDriver::with_refs_generations` the status service's
generations, and call `Status::invalidate_repository` and the status invalidations after changing a
repository. Call `Broadcaster::settings_changed` when the fetch interval changes. A subscriber
with fetching turned off waits for that signal without a timer after its initial read.

## Good to know

- `vanish.primaryRemote` and `vanish.mirrorRemote` are remote names in the clone's local Git
  config. An unset choice preserves Git defaults. A missing selected remote needs a new choice.
  Status polls resolve a recorded remote base against the current primary, matching the
  longest remote name and checking for a local branch with the same name.
  Push checks the effective destination, including URL rewrites and extra push URLs.
- `mirrors::compare` reads advertised branch tips with `git ls-remote`. Local history checks have
  a budget of 32 distinct pairs and three seconds. Missing proof means unknown. Only an explicit
  rescue fetches a mirror branch and saves its displayed tip in a new local branch.
- Before a conversation rewind, `prepare_restore` pins the root and captured submodule commits
  and checks that their LFS objects are local. `restore_prepared` checks again at each write
  and cannot download missing objects. If a later checkout fails, it puts back the folders
  it started changing and restores their saved indexes. Incomplete recovery leaves the
  pre-rewind refs and any outstanding index copies under the Git directories.
- Reading LFS status stays local. A download runs `git lfs pull` for the current ref and primary.
  The open Git panel recounts pointers after the transfer, even on a partial failure.
  Recheck the effective LFS address just before downloading or pushing. A third host requires
  confirmation for that transfer. Keep hook output private, including signed URLs.
- A move previews changed working files and nonignored untracked paths with read-only Git
  status and file sizes. The estimate excludes history and compression. For each child checkout,
  Git can report the root, common directory and verified HEAD together. Ambiguous answers fall
  back to separate checks. Packing never switches or commits to the source branch.
- An ignored file removed from the index but still on disk blocks a move, including at the
  old name of a rename. The sender checks that the files added to each snapshot relative
  to its staged tree match the paths it listed outside the index.
- The sender records the branch, HEAD, logical index entries and contents of changed,
  untracked and flag-hidden files. It compares the private index and the actual trees
  with that record, including Git's clean conversions and any byte-for-byte copies.
  It checks the source again after packing and after upload,
  including subagent worktrees. A change stops the move for review. The delta search uses
  one worker and a 32 MiB window.
- A landing creates its own empty directory and records the move id in Git's worktree
  metadata before filling the checkout. The receiver calls `Applied::accept` after import.
  Undo needs a matching id and a valid registration in both directions. An older worktree
  without that evidence stays in place for review.
- GitHub and Gitea pull requests belong to `vanish-github`.
- A non-UTF-8 path in status is shown lossily.
- The `GitDriver` operations are cancelled through their token; dropping the future skips their cleanup.
  Checkpoint capture and restore clean up either way.
- `GitDriver`, `CommitDriver` and `status` each have their own small command wrapper over `git::Git`.
  They should become one.

## Tests

Most tests take the steps of their scenarios on temporary repositories and compare with a recording
in `tests/recorded` (one `.json.gz` for each test): what every step answered, and the files, index
and refs it left behind. A scenario that ends differently on another system than Windows is recorded
a second time, under that system's name. The tests need only `git`; symlink scenarios are skipped
where the user may not create links. Some answers hold Git's own words and habits: the recordings are
of Git 2.56 on Windows, and of Git 2.43 on Linux with `/tmp` on a file system of its own. Another Git
can fail a test without a fault in this crate.

`VANISH_RENEW=1 cargo test -p vanish-git` writes the recordings again from what this crate does now.
That makes any change pass, so run the tests without it first and look at each difference.

Run `cargo nextest run -p vanish-git --test remotes` for the local remote tests. Add
`homes::`, `mirrors::` or `lfs::` to select one module.

Checkpoint diffs and undo with Git LFS run by default. The checkpoint recording and capture tests
are marked `#[ignore]`. After a change to that code, run
`cargo test -p vanish-git --test checkpoints --test behavior -- --ignored`. Use `VANISH_RENEW=1`
to record them again. `vanish-core` has three more in `--test effects` and `--test launch`.

Status cost: `cargo test --release --test status_bench -- --ignored --nocapture`.

Not exercised: symlinks on Windows without that privilege, git-annex, reftable.
