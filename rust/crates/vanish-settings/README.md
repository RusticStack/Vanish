# vanish-settings

The server's configuration, its data folder and the cleanup of what it stores.
Attachments, image types and asset addresses are in `vanish-workspace`.

| Module        | Replaces (`apps/server/src`)                                  |
| ------------- | --------------------------------------------------------------- |
| `paths`       | `config.ts` (folders and files)                                 |
| `ownership`   | `serverOwnership.ts` (the lock itself is `vanish-db`'s)         |
| `settings`    | `serverSettings.ts`, `applyServerSettingsPatch` (shared)        |
| `keybindings` | `keybindings.ts` and `packages/shared/src/keybindings.ts`       |
| `cleanup`     | `storageCleanup.ts`                                             |
| `watch`       | `watchDirectoryReplacements.ts`                                 |

## Using it

- Data folder: `paths::base_dir` (`~/.vanish` or `VANISH_HOME`; never another program's),
  then `DataPaths::new` and `ensure`.
- `Settings` and `Keybindings` calls do file I/O; call them from a blocking thread. `watch`
  reloads them and tells subscribers. Send clients `Settings::for_client`, never `get`.
- Cleanup needs a `cleanup::Host` (threads, projects, terminals, live sessions, holds, pull
  requests). Spawn `StorageCleanup::run`; call `thread_deleted` and `session_stopped`.
  Its safety rests on the host: a `hold` must keep sessions, terminals and thread commands
  out until dropped, and `snapshot` must list every thread, deleted ones included.

## Not ported

- Themes, language and telemetry settings, dropped providers and hosts, managed policy, and
  every migration of old settings files.
- Task folders (several checkouts side by side): their worktrees are kept and say so.
- Theme shortcuts, so the defaults digest differs from the TypeScript client's.
- Checkpoint refs under the old `refs/t3/checkpoints/` prefix (nothing writes them here).

## Stricter than the original

Cleanup never looks into, and a worktrees setting cannot open, a folder that is, holds or
lies inside a T3 Code or Orca install.

## Fixtures

`tests/fixtures/*.json` come from the TypeScript; regenerate with
`VANISH_REPO=<repo> node tests/fixtures/generate.mjs`. Never edit them by hand.
