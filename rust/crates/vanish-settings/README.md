# vanish-settings

The server's configuration, its data folder and the cleanup of what it stores.
Attachments, image types and asset addresses are in `vanish-workspace`.

| Module        | What it does                                                             |
| ------------- | ------------------------------------------------------------------------ |
| `paths`       | the data folder and everything in it                                     |
| `ownership`   | one server per data folder, and where it listens (the lock: `vanish-db`) |
| `settings`    | a sparse `settings.json`, its secrets, the patches clients send          |
| `keybindings` | the user's rules over the defaults, and what is sent to clients          |
| `cleanup`     | removes worktrees, browser artifacts, logs and checkpoint refs           |
| `watch`       | tells when a file or folder changes, also after it was replaced          |

## Using it

- Data folder: `paths::base_dir` (`~/.vanish` or `VANISH_HOME`; never another program's),
  then `DataPaths::new` and `ensure`.
- `Settings` and `Keybindings` calls do file I/O; call them from a blocking thread. `watch`
  reloads them and tells subscribers. Send clients `Settings::for_client`, never `get`.
- Cleanup needs a `cleanup::Host` (threads, projects, terminals, live sessions, holds, pull
  requests). Spawn `StorageCleanup::run`; call `thread_deleted` and `session_stopped`.
  Its safety rests on the host: a `hold` must keep sessions, terminals and thread commands
  out until dropped, and `snapshot` must list every thread, deleted ones included.

## What cleanup leaves alone

- Task folders (several checkouts side by side): their worktrees are kept and say so.
- Other programs: it never looks into, and a worktrees setting cannot open, a folder that is,
  holds or lies inside a T3 Code or Orca install.

## Fixtures

`tests/fixtures/*.json` are recorded: patches with the settings they gave, and key bindings with
what they did.
