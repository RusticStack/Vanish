# vanish-workflows

Workflows, scheduled tasks and webhook triggers.

## Use

Open `tasks::ScheduledTasks` and `workflow::Workflows` over the one database with one shared
`Notify`, then:

- spawn `run_timer` once, after the launch host and core recovery are ready. Its first pass
  starts queued webhook deliveries, including windows that expired while the server was down.
  Until a deadline or a change, only the wall clock needs checking. With no deadline the timer
  sleeps until a change.
- keep the value of `Workflows::watch_files`;
- send `/api/hooks/{id}/{token}` to `handle_hook`, with both parts percent-decoded once;
- implement `host::Host` (projects, threads, sends, agent turns, secrets, settings, notifications);
- share `vanish_core::pulls::PullRequests::follow` with chat watches for `Host::follow_pull_request`.
  A `wait_pull_request` URL keeps the full Gitea instance, including its port and base path,
  so equal repository names and numbers on different sites stay separate.
- call `delete_for_thread` and `move_thread_tasks` when threads go or move;
- notify that `Notify` when a setting this crate reads changes.

On shutdown, await `Workflows::close` before closing the database. It stops running commands
and waits for the command runners. A descendant can outlive its parent.

The public methods are the RPC methods of `workflows.*` and `scheduledTasks.*`.

## Workflow files

Declarative YAML, described in the [workflow skill](../../../skills/vanish-workflows/SKILL.md), which
`vanish_workflow` also answers to agents. No JavaScript engine; custom logic is a step
that runs a command.

## What is kept

- Each step is on disk before it starts. A finished step never runs again. A command without a
  recorded result pauses the run, including cleanup. Check its effects and that all writers have
  exited before resuming. A scheduled retry after a recorded failure keeps its date.
- An agent step asks the host for the same turn by key. Cancellation stores the destination and
  key or known turn in the same commit, then retries until the host confirms the stop. This
  survives a lost start reply, a restart and switching off new workflows. If all attempts to
  obtain a start reply fail after a possible delivery, the run also records a stop for that key.
- A run goes by the loaded file of its name and version, else by the copy it started with.
- Schedules go by the server's clock. A time that a clock change skips runs that much later, and one
  that happens twice runs once.
- A task's webhook delivery is stored in a queue before it is answered. Recovery checks the
  original command ID. Only an accepted receipt confirms a send. A refusal stays on the task
  with its reason, and an unreadable receipt leaves the run pending on the same server.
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
