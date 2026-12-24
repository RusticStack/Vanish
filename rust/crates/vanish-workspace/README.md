# vanish-workspace

Projects on disk for the Vanish server. Calls block; run them off the async runtime.

## What it covers

| Module | Replaces (apps/server/src unless noted) |
| --- | --- |
| `paths`, `root`, `known` | `workspace/WorkspacePaths.ts`, `KnownWorkspaces.ts`, `hostDrivePath.ts` |
| `files`, `media` | `workspace/WorkspaceFileSystem.ts`, `fileHeaderMimeType.ts` |
| `entries`, `index`, `rank`, `content`, `gitfacts`, `grams` | `workspace/WorkspaceEntries.ts`, `WorkspaceSearchIndex.ts`, `IgnorePatterns.ts` |
| `folders`, `project`, `favicon` | `WorkspaceFolders.ts`, the loader of the project file, `ProjectFaviconResolver.ts` |
| `attachments`, `assets`, `serve`, `signer`, `dimensions` | `attachmentStore.ts`, `assets/`, `MediaFile.ts`, `PayloadSigner.ts` |
| `identity` | `project/RepositoryIdentityResolver.ts` |
| `lease` | `workspaceLease.ts` |
| `taskfolders`, `restore`, `managed` | `TaskFolders.ts`, `restoreMissingWorktree.ts`, `ManagedProjectFolders.ts` |

Wire shapes are those of `vanish-contracts`.

## What the caller supplies

- `git::Git` (run git, stream stdout), `known::KnownRoots`, the signing key, the HTTP routes.
- `taskfolders::Worktrees` (worktree and branch operations, over `vanish-git`) and
  `taskfolders::TaskHost` (projects, threads, the `task_folders` and
  `layout_command_approvals` tables, settings, policy, running a layout command).
- `managed::ProjectHost`. Recording an approval stores `taskfolders::command_hash`.
- For vanish-terminal's `workspace_lease` hook: `lease::Leases::workspace` or `terminal`
  on a blocking thread; the returned `Lease` is `Send` and releases on drop.
- Before issuing a `WorkspaceFile` URL, `known::assert_contains` on its folder.

## Limits

Disk calls made for a request give up after 10 s (8 at once per volume, 64 in all), so a
hung share does not stall other folders. A write that timed out may still land later.
Content search returns pages (250 ms each, 5 s while first reading a tree), reads with at
most 8 threads and stops on `types::Cancel`.

## Differences from the original

- Equal search scores order by modification time and path; the original leaves them in an
  arbitrary order, so the first hit can differ between such ties.
- The listing holds every visible file; the original could drop the oldest ones when more
  than 25,002 files were indexed before ignored ones were filtered out.
- The index is rebuilt after a change instead of patched; it is capped at 500,000 files.
- `truncated` also marks an answer that may be incomplete: a changed tree still being
  read, a failed read that may work later, or Git not answering.
- Task folder creation is cancelled between steps (through `Worktrees::create_worktree`
  too). Repository identities are cached for a fixed time, without a config file check.
- Windows: reserved names, streams and names ending in dots or spaces are refused;
  `\??\` paths count as network paths; media revisions use the write time. Links in a
  plain project's task folder need the symlink right, as before.

## Missing

Cloning (`vanish-github`), project records, agent session import, setup script terminals,
MCP app and HTML-render script injection, document text extraction, source control media,
tool output images, native app icons, theme backgrounds, image proof by content.

## Tests

`cargo test -p vanish-workspace` needs `git`. `tests/fixtures/record.mjs` re-records the
original's answers for a tree of odd names. `examples/measure.rs` times listing and search.
File-link cases print `SKIPPED` on a Windows user that cannot create symbolic links. Not
run on Linux.
