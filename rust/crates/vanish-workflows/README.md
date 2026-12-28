# vanish-workflows

Workflows, scheduled tasks and webhook triggers.

## Use

Open `tasks::ScheduledTasks` and `workflow::Workflows` over the one database with one shared
`Notify`, then:

- spawn `run_timer` once (the only timer; with nothing due it sleeps until something changes);
- keep the value of `Workflows::watch_files`;
- send `/api/hooks/{id}/{token}` to `handle_hook`, with both parts percent-decoded once;
- implement `host::Host` (projects, threads, sends, agent turns, secrets, settings, notifications);
- share `vanish_core::pulls::PullRequests::follow` with chat watches for `Host::follow_pull_request`.
  A `wait_pull_request` URL keeps the full Gitea instance, including its port and base path,
  so equal repository names and numbers on different sites stay separate.
- call `delete_for_thread` and `move_thread_tasks` when threads go or move;
- notify that `Notify` when a setting this crate reads changes.

On shutdown, await `Workflows::close` before closing the database. It stops the running commands
and waits for them to release their files. Their steps stay open for the next start.

The public methods are the RPC methods of `workflows.*` and `scheduledTasks.*`.

## Workflow files

Declarative YAML, described in the [workflow skill](../../../skills/vanish-workflows/SKILL.md), which
`vanish_workflow` also answers to agents. No JavaScript engine; custom logic is a step
that runs a command.

## What is kept

- A run and each step is a row before the next thing happens. A finished step never runs again; a
  command cut off by a restart runs again, an agent step asks the host for the same turn by key.
- A run goes by the loaded file of its name and version, else by the copy it started with.
- Schedules go by the server's clock. A time that a clock change skips runs that much later, and one
  that happens twice runs once.
- A task's webhook delivery is stored in a queue before it is answered.
- Nothing switches accounts. A turn's model is what the step or task names.

## Decisions

- There is no store and no query over other runs, and there are no built-in actions and triggers for
  issues and pull requests.
- No run is ever `retired`: each keeps its file.
- Every accepted task delivery survives a restart.
- JSON integers beyond 64 bits lose digits in webhook placeholders.

## Tests

`tests/original.rs` compares schedules, templates, filters and signatures with recorded results.
`tests/workflows.rs` and `tests/tasks.rs` use a real database, real commands, a stand-in core and a
settable clock. For `wait_pull_request` they send the readings themselves; vanish-core tests that a
follower gets them.
