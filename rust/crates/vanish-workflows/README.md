# vanish-workflows

Workflows, scheduled tasks and webhook triggers. Replaces `apps/server/src/workflows/`,
`scheduledTasks/` and `scheduling/`.

## Use

Open `tasks::ScheduledTasks` and `workflow::Workflows` over the one database with one shared
`Notify`, then:

- spawn `run_timer` once (the only timer; with nothing due it sleeps until something changes);
- keep the value of `Workflows::watch_files`;
- send `/api/hooks/{id}/{token}` to `handle_hook`, with both parts percent-decoded once;
- implement `host::Host` (projects, threads, sends, agent turns, secrets, settings, notifications);
- answer `Host::follow_pull_request` from the sweep that reads the pull requests of chats
  (`vanish_core::pulls::PullRequests::follow`), so a wait costs no request of its own;
- call `delete_for_thread` and `move_thread_tasks` when threads go or move;
- notify that `Notify` when a setting this crate reads changes.

The public methods are the RPC methods of `workflows.*` and `scheduledTasks.*`.

## Workflow files

Declarative YAML, described in the [workflow skill](../../../skills/vanish-workflows/SKILL.md), which
`vanish_workflow` also answers to agents. No JavaScript engine; custom logic is a step
that runs a command. TypeScript workflow files are reported as not loaded.

## What is kept

- A run and each step is a row before the next thing happens. A finished step never runs again; a
  command cut off by a restart runs again, an agent step asks the host for the same turn by key.
- A run goes by the loaded file of its name and version, else by the copy it started with.
- Schedules follow `Schedule.ts` on the server's clock, including its daylight-saving behavior.
- A task's webhook delivery is stored in a queue before it is answered.
- Nothing switches accounts. A turn's model is what the step or task names.

## Different from the TypeScript server

- Workflows are YAML. Gone: the `store`, `runs()`, built-in issue and pull request actions, issue
  and pull request triggers, `workflows.about` (only the dropped pages used it), policy limits.
- No run is ever `retired`: each keeps its file.
- Every accepted task delivery survives a restart, not only coalesced ones.
- JSON integers beyond 64 bits lose digits in webhook placeholders.

## Not tested

- `wait_pull_request` against GitHub: the tests send the readings themselves, and vanish-core tests
  that a follower gets them.
- `run_now`, webhook delivery log listing, token rotation, thread-bound tasks with a busy thread,
  steering, `delete_for_thread`, `move_thread_tasks`, saving and deleting definitions, watchers.
- Linux.

## Tests

`tests/original.rs` compares with what the TypeScript code did, recorded by
`tests/fixtures/record.mjs`. `tests/workflows.rs` and `tests/tasks.rs` use a real database, real
commands, a stand-in core and a settable clock.
