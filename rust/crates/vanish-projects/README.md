# vanish-projects

Adds, changes, removes and clones projects, and moves threads between them.

| Module | Replaces | What it does |
|---|---|---|
| `projects`, `tracked`, `settings` | `project/ProjectService.ts` | create, bootstrap, update, tracked folders, delete with the threads, finish a clone, find by id or folder, where to look for a removed worktree's files |
| `sync` | the folder sync in `ProjectService.ts` | `sync_folders` |
| `container` | `project/worktreeContainer.ts` | recognizes a folder that only holds worktrees |
| `mutate`, `clone` | `project/ProjectMutation.ts`, `start` of `project/ProjectCloneTracker.ts` | `projects.mutate`, `projectClone.start` |
| `managed` | the project side of `project/ManagedProjectFolders.ts` | `vanish_workspace::managed::ProjectHost` |
| `workspaces` | `project/ThreadWorkspaceService.ts` | `threads.moveWorkspace`, `projects.createFromThread`, `projects.ensureScratch`, `projects.createNew` |

## What the server supplies

- `Commands`: every change of stored state. Implemented here for `vanish_core::dispatch::Dispatcher`.
- `ProjectSettings`: one project's entry in `projectSettingsOverrides`, over `vanish_settings`.
- `Host`: repository identity and icon of a folder, whether a path is a managed worktree, whether a
  thread's worktree is still being set up, moving scheduled tasks, reading Git status after a clone.
- A call to `sync_folders` for each project when a client opens the project list. Nothing here runs
  by itself.

`Project`, `ProjectMutationError`, `ProjectCloneStartError` and the other answers are the contract
types with today's tags and texts. `managed_failure` turns a `ManagedError` into the answer of its
two methods, and `WorkspaceError` converts with `into()`.

## Different from the TypeScript server

- Whatever changes something runs to its end once called. A client that disconnects no longer stops
  it between two steps.
- Settings sent with a project are saved before its command and taken back when the command is
  refused. Before, the command was checked first and the settings saved inside its transaction,
  which the dispatcher has no place for. A crash between the two leaves the settings, as before.
- Folders are looked for only when `sync_folders` is called, not on every read of a project, and
  the 30 seconds count from the end of a scan.
- A refused command is stored as text. A repeat reads the kind of the refusal back from it
  (`error::repeated`), which depends on the texts of `vanish_core::model::Error`.
- An update that names the folder a project already has does not check that the folder exists.
- `create` refuses the id of a deleted project itself, since the dispatcher sees active ones only.

## Not here

- `snapshot`, `listPage`, the shell lists and `topologyRevision`: `vanish_core::read` and the
  store's publications have what they are made from.
- Telemetry, and importing threads of the old database before a deletion.
- The texts of `ManagedError` and of a new project's README, in `vanish-workspace`, still say
  "T3 Code".
