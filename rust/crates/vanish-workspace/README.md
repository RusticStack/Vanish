# vanish-workspace

Projects on disk for the Vanish server. Calls block; run them off the async runtime.

## What it covers

| Module | What it does |
| --- | --- |
| `paths`, `root`, `known` | paths that come from clients, and which folders belong to something the server knows |
| `files`, `media` | reads, describes and writes single files; tells their types |
| `entries`, `index`, `rank`, `content`, `gitfacts`, `grams` | lists and browses a workspace, finds files by name and by content |
| `folders`, `project`, `favicon` | the repositories inside a project folder, its `vanish.json`, its icon |
| `attachments`, `assets`, `serve`, `signer`, `dimensions` | stored attachments, signed URLs for files and the answers to them |
| `identity` | which repository a folder belongs to, told by its remotes |
| `lease` | who may work in a folder at the same time |
| `taskfolders`, `restore`, `managed` | task folders, worktrees checked out again, folders the server makes itself |

Wire shapes are those of `vanish-contracts`.

## What the caller supplies

- `git::Git` (run git, stream stdout), `known::KnownRoots`, the signing key, the HTTP routes.
- `taskfolders::Worktrees` (worktree and branch operations, over `vanish-git`) and
  `taskfolders::TaskHost` (projects, threads, the `task_folders` and
  `layout_command_approvals` tables, settings, running a layout command).
- `managed::ProjectHost`. Recording an approval stores `taskfolders::command_hash`.
- For vanish-terminal's `workspace_lease` hook: `lease::Leases::workspace` or `terminal`
  on a blocking thread; the returned `Lease` is `Send` and releases on drop.
- Give `Files::with_leases` the same leases used by moves. A snapshot can exclude editor
  saves for its final source check. A save holds its path until its disk worker finishes.

## Limits

Disk calls made for a request give up after 10 s (8 at once per volume, 64 in all), so a
hung share does not stall other folders. A write that timed out may still land later.
A read or retry of that path waits for the worker to finish, with its own time limit.
Guarded saves check the same file handle they write, leave matching contents alone and
preserve hard links. An interrupted write can leave partial contents.
Content search returns pages (250 ms each, 5 s while first reading a tree), reads with at
most 8 threads and stops on `types::Cancel`.

## Good to know

- Equal search scores order by modification time and path. The original left them in an
  arbitrary order, so tests compare such ties as sets.
- The index is rebuilt after a change instead of patched; it is capped at 500,000 files.
- `truncated` also marks an answer that may be incomplete: a changed tree still being
  read, a failed read that may work later, or Git not answering.
- Task folder creation is cancelled between steps (through `Worktrees::create_worktree` too).
- Repository identity follows the clone's chosen primary. A cached identity lasts up to
  15 minutes while the shared Git config stamp matches. A missing identity lasts up to
  a minute. Open projects keep their last published answer while Git refreshes it. The
  512-entry limit applies to other folders. The picker reuses results for at most 10
  seconds with a matching stamp.
- Windows: reserved names, streams and names ending in dots or spaces are refused;
  `\??\` paths count as network paths. Links in a plain project's task folder need the
  symlink right.

## Not here

Cloning (`vanish-github`), project records (`vanish-projects`), setup scripts (`vanish-setup`),
images in a tool's output and the text of documents (`vanish-assets`). A file with the extension of
an image is taken for one.

## Tests

`cargo test -p vanish-workspace` needs `git`. `tests/fixtures` holds recorded
answers for a tree of odd names. `examples/measure_workspace.rs` times listing and search.
File-link cases print `SKIPPED` on a Windows user that cannot create symbolic links.
