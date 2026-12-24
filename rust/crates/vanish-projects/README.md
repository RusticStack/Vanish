# vanish-projects

Adds, changes, removes and clones projects, and moves threads between them.

| Module | What it does |
|---|---|
| `projects`, `tracked`, `settings` | create, bootstrap, update, tracked folders, delete with the threads, finish a clone, find by id or folder, where to look for a removed worktree's files |
| `sync` | `sync_folders`: looks for the repositories inside a project's folder |
| `container` | recognizes a folder that only holds worktrees |
| `mutate`, `clone` | `projects.mutate`, `projectClone.start` |
| `managed` | `vanish_workspace::managed::ProjectHost` |
| `workspaces` | `threads.moveWorkspace`, `projects.createFromThread`, `projects.ensureScratch`, `projects.createNew` |

## What the server supplies

- `Commands`: every change of stored state. Implemented here for `vanish_core::dispatch::Dispatcher`.
- `ProjectSettings`: one project's entry in `projectSettingsOverrides`, over `vanish_settings`.
- `Host`: repository identity and icon of a folder, whether a path is a managed worktree, whether a
  thread's worktree is still being set up, moving scheduled tasks, reading Git status after a clone.
- A call to `sync_folders` for each project when a client opens the project list. Nothing here runs
  by itself.

`Project`, `ProjectMutationError`, `ProjectCloneStartError` and the other answers are the contract
types. `managed_failure` turns a `ManagedError` into the answer of its two methods, and
`WorkspaceError` converts with `into()`.

## Good to know

- Whatever changes something runs to its end once called, also when the client disconnects.
- Settings sent with a project are saved before its command and taken back when the command is
  refused: the dispatcher has no place for them in its transaction. A crash between the two leaves
  the settings.
- Folders are looked for only when `sync_folders` is called, not on every read of a project. The 30
  seconds between two scans count from the end of the first.
- A refused command is stored as text. A repeat reads the kind of the refusal back from it
  (`error::repeated`), which depends on the texts of `vanish_core::model::Error`.
- An update that names the folder a project already has does not check that the folder exists.
- `create` refuses the id of a deleted project itself, since the dispatcher sees active ones only.

## Not here

- Reading projects and telling clients of changes: `vanish_core::read` and the store's publications.
- The texts of `ManagedError` and of a new project's README: `vanish-workspace`.
