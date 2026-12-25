# vanish-settings

The server's configuration, its data folder and the cleanup of what it stores.
Attachments, image types and asset addresses are in `vanish-workspace`.

## Using it

- Data folder: `paths::base_dir` (`~/.vanish` or `VANISH_HOME`; never another program's),
  then `DataPaths::new` and `ensure`.
- `Settings` and `Keybindings` calls do file I/O; call them from a blocking thread. `watch`
  reloads them and tells subscribers. Send clients `Settings::for_client`, never `get`.
- Cleanup needs a `cleanup::Host`. Spawn `StorageCleanup::run`; call `thread_deleted` and
  `session_stopped`. Its safety rests on the host: a `hold` must keep out of the folder whatever
  starts work there until it is dropped, and `snapshot` must list every thread, deleted ones
  included.

## What cleanup leaves alone

- Task folders (several checkouts side by side): their worktrees are kept and say so.
- Other programs: it never looks into, and a worktrees setting cannot open, a folder that is,
  holds or lies inside a T3 Code or Orca install.

## Fixtures

`tests/fixtures/*.json` are recorded: patches with the settings they gave, and key bindings with
what they did.
