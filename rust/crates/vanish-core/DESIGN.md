# vanish-core design

The core takes commands, decides events, stores them with their read tables, and runs the effects.
It replaces `apps/server/src/orchestration-v2` (without `legacy/`). TypeScript file names below are
relative to that folder. Fixtures are in `tests/fixtures`, made by `tests/record`.

Owner decision of 2026-12-23: no sign-in. The core has no scopes, sessions, device identities or
permission checks; every client may do everything. `createdBy`, `creationSource` and
`senderThreadId` say where a message came from and stay as data. The token that ties an agent's
MCP call to a thread belongs to the MCP server, not to this crate.

Also gone: legacy import, dropped providers, projection rebuild from legacy rows.

## 1. Modules

One crate. "Pure" means: no clock, no random ids, no writes, no network, no processes.

| Module | Replaces | In → out | Must not |
|---|---|---|---|
| `ids` | provider-core `IdAllocator.ts` | kind, parts, random source → id | read a clock or a global random source |
| `model` | parts of `EffectOutbox.ts`, contracts internal commands | shared types (section 7) | hold logic |
| `decide` | `Orchestrator.ts` (`dispatchOnce` and its planners), `CommandPolicy.ts`, `QueuedRunOrder.ts`, planning parts of `ThreadForkService.ts`, `ContextHandoffService.ts`, `ProviderSwitchService.ts`, `ProjectCommands.ts` | command, state view, facts, now, ids → events, effects, effects to cancel, or an error | write, call a provider, spawn, await anything but reads of the view |
| `dispatch` | `dispatchWithReceipt`, `ThreadCommandExecutor.ts`, `ThreadManagementService.ts`, `ThreadLaunchService.ts` | command → receipt check, per-thread lock, facts, `decide`, commit, follow-ups | decide anything itself |
| `store` | `EventSink.ts`, `ProjectionStore.ts` (writes), `EventStore.ts`, `CommandReceiptStore.ts`, `EffectOutbox.ts` (rows), `TurnItemPositionStore.ts`, `ProjectStore.ts`, `ProjectionMaintenance.ts`, `persistence/OrchestrationEventStore.ts` | one commit: receipt, events, rows, outbox → stored events | decide, publish before commit |
| `read` | `ProjectionStore.ts` (reads), `threadHistoryPaging.ts`, `ThreadSearch.ts`, `ThreadFind.ts`, `messageSearchIndex.ts`, `WireProjection.ts` | connection, query → contract values | write |
| `streams` | `ThreadStream.ts`, `ShellStream.ts`, `ShellChangeLog.ts`, `ThreadLiveEventCoalescer.ts`, `LiveStreamBudget.ts`, `CommandOutputHub.ts`, `ThreadViewers.ts`, subscribe handlers in `ws.ts` | committed events → `vanish_rpc::Service` items | read the event log for anything but a bounded resume |
| `react` | reactors at the end of `Orchestrator.ts`, `RunFinalizationService.ts`, `ProviderContinuationService.ts`, `ThreadSettlementService.ts`, limit recovery, pull request and title workers | committed event → internal commands or writes | keep a fact only in memory that restart cannot find again |
| `effects` | `EffectWorker.ts`, claim rules in `EffectOutbox.ts`, `ProviderTurnStartService.ts`, `ProviderTurnControlService.ts`, `Checkpoint*Service.ts` (git work is `vanish-git`), cleanup | outbox row → calls, then success, retry or failure | hold a database transaction across an await on a process |
| `sessions` | `ProviderSessionManager.ts`, `RunExecutionService.ts`, `ProviderEventIngestor.ts`, `ProviderCommitBatch.ts`, `assistantStreaming.ts`, record-building half of `Adapters/*.ts` | provider updates → events through `store` | decide command rules |
| `recovery` | `ProviderRuntimeRecoveryService.ts`, `RestartContinuation.ts`, `RestartBackgroundNote.ts`, `DelegateLaunches.ts` | stored state at start or stop → writes | start effects before it finishes |

Decisions today read the store as they go (`getThreadRecords` alone has over 100 call sites). Keep that shape: `decide` gets a `View` that loads a thread's records on
first use from the open read connection and remembers them for this one command. Everything that is
not in the database (provider capabilities, live session flags, settings, project folder
checks) is collected by `dispatch` into a plain `Facts` struct first. One exception: the runtime policy depends on the thread and
model the decision picks, so `Facts` holds a resolver for it. The decision
recordings carry exactly these: `state`, `settings`, `asked`, `now`, `ids`.

### Background notifications: `orchestration.subscribeAttention` (our own addition)

A phone in the background keeps one quiet connection and gets only what deserves a notification.
Today's wire has nothing that fits (`subscribeShell` sends every change of every thread), so this is
new. It belongs to `streams`; `vanish-contracts` does not have it yet.

- Input: `{ afterSequence?: number }`.
- Items: `{ kind: "attention", sequence, threadId, title, attention, text }` with `attention` one of
  `finished`, `failed`, `approval`, `question`, `cleared` (with `clears`, the sequence of the item
  it withdraws) and, when another server's item is passed on, `origin`; `{ kind: "gap", sequence }` when older rows than the
  cursor's next were already dropped; `{ kind: "synchronized", sequence }` once, after the replay.
  `text` is plain, at most 200 characters. Nothing else is ever sent: no deltas, no updates.
- `finished`: a run turns `completed`; `failed`: a run turns `failed` (a stop is neither). Not for
  subagent or delegated child threads, whose results go to their parent.
- `approval`: a runtime request of an approval kind becomes `pending`. `question`: a `user_input`
  request becomes `pending`, or a turn item that waits for the user (secret, link, handoff request)
  becomes `waiting`. These two also come from child threads: somebody has to answer them.
- Text: the last assistant message, the run's error, the request's prompt, the first question.
- Storage: the commit that changes the state also writes a row in `attention`, so nothing is lost
  between commit and send and event pruning does not matter. One row per (kind, run or request id).
- Without `afterSequence`: the rows of requests still open, then `synchronized` with the newest
  sequence, then live. With it: every later row in order, `synchronized`, then live.
- It reads the table only when a new row is committed; no timer, no polling.

## 2. Database (fresh, through `vanish_db::Schema`, no migrations from today)

Every record keeps its contract JSON in `body`. A column exists only if SQL filters, joins or sorts
on it. Times are integer milliseconds in columns; the JSON keeps ISO text.

| Table | Columns besides `body` | Indexes |
|---|---|---|
| `events` | `seq` (autoincrement), `thread_id`, `project_id`, `type`, `command_id`, `at` | `(thread_id, seq)`; `(command_id)` where not null |
| `receipts` (no body) | `command_id` pk, `thread_id`, `project_id`, `type`, `accepted_at`, `result_seq`, `status`, `error` | pk |
| `outbox` | `id` pk, `thread_id`, `command_id`, `type`, `lane`, `status`, `attempts`, `available_at`, `created_at`, `completed_at`, `last_error` | pending: `(lane, available_at)`; open: `(thread_id)`; settled: `(completed_at)` |
| `projects` | as `projection_projects` today | pk, `(workspace_root)` |
| `threads` | `id`, `project_id`, `parent_id`, `root_id`, `archived_at`, `deleted_at`, `settled_at`, `worktree`, `updated_at`, `next_ordinal`, `origin` (import) | `(project_id)`; live: `(updated_at)`; settled: `(settled_at)`; `(parent_id)` |
| `shell` | `thread_id` pk: the finished shell row | pk |
| `runs` | `id`, `thread_id`, `ordinal`, `status`, `completed_at` | `(thread_id, ordinal)`; live runs |
| `items` | `id`, `thread_id`, `ordinal`, `run_id`, `node_id`, `type`, `status`, `inline_output` | pk `(thread_id, ordinal)`; `(id)` unique; `(run_id)`; open items; user messages |
| `messages` | `id`, `thread_id`, `run_id`, `created_at` | `(thread_id, created_at, id)` |
| `records` | `thread_id`, `kind`, `id`, `run_id`, `status` (attempts, nodes, provider threads and turns, requests, plans, checkpoint scopes, checkpoints, handoffs) | pk `(thread_id, kind, id)` without rowid; `(id)` |
| `subagents` | `id`, `thread_id`, `child_thread_id`, `run_id`, `status`, `delivery` | `(thread_id)`; `(child_thread_id)`; open remote tasks |
| `transfers` | `id`, `source_thread_id`, `target_thread_id`, `target_run_id`, `type`, `status` | by source; by target |
| `provider_sessions`, `session_threads` | `id`, `status`; `(session_id, thread_id)` | pk, `(thread_id)` |
| `attention` | `seq` pk (the event's), `thread_id`, `kind`, `ref_id`, `title`, `text`, `at` | pk; `(kind, ref_id)` unique; keeps the newest 1000, at most 30 days |
| `launches` | as `orchestration_v2_thread_launch_workflows` today | pk |
| `search`, `search_cjk` | contentless FTS5 (trigram; CJK bigrams), as today | — |

The outbox drops `lease_owner` and `lease_expires_at`: one process. Compare recorded rows without them.

Why this costs less than today, where it can be shown:
- Writes: migrations 055 and later leave about 120 indexes and triggers on orchestration tables (23 on
  turn items, 18 each on threads and runs). The list above has about 30 and no triggers.
- Writes: item counts live in three tables kept by eight triggers (`turn_item_counts`,
  `thread_item_counts`, ordinal buckets) plus `turn_item_positions`. Here: `threads.next_ordinal` and a
  count in the shell row.
- Writes: one receipt table instead of two; an event row has 7 columns instead of 14.
- Reads: the shell today reads eight projection tables and derives each row on every read
  (`ProjectionStore.ts`, `readShellSnapshot`). Here the writer updates `shell` in the same commit and
  the shell reads one table. This costs a little on writes that change a shell row.
Not shown: real timings. Measure before adding any index; `store` tests should print query plans.

Kept from today: events are kept about one day (`ProjectionMaintenance.ts:71`) for resume only; read
tables are the truth and cannot be rebuilt from the log. Settled outbox rows are pruned after 7 days,
500 per batch.

If paging by position (`getTimelinePage`) needs dense positions after deletions, add the ordinal
bucket table back; decide it from `projections.jsonl.gz`, not by guess.

## 3. Memory, many threads, limits

Loaded at start: nothing per thread. Recovery asks the database for the threads with unfinished work
(`getRecoveryThreadIds` today) and handles them one at a time. An idle thread costs no memory.
Loaded per command: the `View`, dropped when the command ends. Held while a turn runs: its session
handle, the open items it is streaming, and their coalescing buffers. No projection cache; SQLite's
page cache is the cache. Today's one (timeline index for 8 threads) is added only if measured.
Per-thread locks and mailboxes are removed when their last user leaves.

| Queue or buffer | Limit |
|---|---|
| commands waiting on one thread | 64, then the caller waits |
| provider updates | the crate's own flow control (Claude 1 MiB credit per session); no second queue |
| commit batching | 64 updates or 1 MiB per transaction, held at most 100 ms, backlog 256; a later snapshot replaces an earlier one of the same entity; viewed threads first; 30 s starvation rule |
| committed events to subscribers | 1000 items or 8 MiB per subscriber, then that stream fails and the client resubscribes (today's budget; today's hub in `EventSink.ts:341` is unbounded) |
| thread resume | replay at most 128 events and 1 MiB, else a snapshot; raw payload check 1 MiB |
| shell stream | batches of 512 or 50 ms; resume gap 1000; replay 8 MiB; 25 newest settled; change log 50 aggregates |
| effect wakeups | one `Notify` per lane; no 30 s poll; sleep to the next `available_at` |
| effect lanes (running / hard cap / slot wait) | control 8/16/30 s, turns 20/64/10 s, titles 3/3/30 s, housekeeping 4/8/30 s |
| attention subscriber | 64 rows queued, then it re-reads the table from its last sequence |
| command output | 64 live and 16 finished commands, 16 KiB appends, one frame per 100 ms |
| sessions | idle close 2 min (30 min if it cannot resume), background work may pin at most 4 h |

Database work runs on `vanish_db`'s one writer and four readers. A decision reads on the writer inside
the per-thread lock so what it read is what it commits against.

## 4. What survives a crash

| Crash point | What is on disk | What brings it right |
|---|---|---|
| command received, not committed | nothing | client resends the same command id; it is decided again |
| commit (receipt, events, rows, outbox, cancellations) | all or nothing, one transaction | WAL with `synchronous=NORMAL`: a power cut may lose the newest commits, never part of one |
| committed, not published | everything | clients resume by sequence or take a snapshot |
| committed, reaction not yet run | the event and rows | recovery re-derives from rows: unread steers, subagent results, completion deliveries, held queued runs, captures (outbox) |
| effect pending | the row | runs after restart, except the process-bound kinds below |
| effect running, or done but not marked | row `running`; the side effect may have happened | process-bound kinds are cancelled and their run settled; replay-safe kinds run again, so each must be safe twice |
| provider turn streaming | everything up to the last batch (≤100 ms lost) | recovery ends the run as interrupted and may queue a continuation; the provider's own transcript keeps the rest |
| clean shutdown | — | `prepareForShutdown` writes continuation effects before sessions stop |

Process-bound (`EffectOutbox.ts:164`): apply model selection, apply thread title, turn start, interrupt,
steer, restart, answer a request. Replay-safe (`EffectOutbox.ts:150`): continue after restart, detach,
rollback, checkpoint capture, scheduled-task, terminal, preview and attachment cleanup, content purge,
title generation, stop delegated tasks. A reaction that recovery cannot re-derive is a lost action:
package D must list each reactor with the row that finds it again.

## 5. What a provider crate has to offer

The core needs one object per native thread with: open or resume (returns native ids), start turn,
steer, interrupt, answer a request, fork, roll back, compact, stop a background task or subagent, apply
model and title, close, and a stream of updates that ends every turn with exactly one terminal update.
Three real implementations justify one `trait ProviderSession` (today
`ProviderAdapterV2SessionRuntime` in `packages/provider-core`).

Checked against `vanish-claude`, `vanish-codex` and `vanish-acp`. What does not fit:
1. None of them produces orchestration records. They emit provider events; turn items, nodes, provider
   turns, ordinals and subagent cards are built today in `ClaudeAdapter.ts` (18,900 lines) and
   `CodexAdapter.ts` (11,500 lines), which are outside "the core" and in no crate. Package F owns this.
2. Three event vocabularies. Request ids are `u64` (Claude), `String` (Codex, ACP).
3. Claude events carry no turn id and there is no turn-started event; `send` takes raw JSON. The bridge
   must make the turn id and the start update itself.
4. `vanish_claude::Session` is one value with `&mut self` for both commands and `next_event`, so the
   bridge needs one task per session that selects between them. Codex is a `Clone` handle plus one
   `Events` per process that serves many threads: the bridge must route by native thread id. ACP is a
   `&self` handle plus a receiver.
5. Decisions differ: Claude has no "accept always", Codex has no deny feedback. Keep the core's set and
   map in the bridge; an unsupported choice must be an error, not a silent downgrade.
6. Usage-limit reset is `i64` in Claude and RFC 3339 text in Codex; failure class names differ.
7. Claude rollback and fork reopen the session (`SessionStart::Resume{at}`/`Fork`, resume point from
   `history::session_messages` + `resume_session_at`); Codex calls `revert_turns`/`fork_thread`.
8. Claude events carry no background task list; Codex can list live terminals. The core's "background work holds
   completion" rule needs a list built by the bridge from tool and subagent events.
9. `vanish-acp` copies `vanish-codex`'s event and patch files; the bridge should not copy them again.

## 6. TypeScript behavior that looked accidental, and what the port does

| Where | Decision |
|---|---|
| `EffectWorker.ts:59-68, 1036-1060` | "nothing left to interrupt" is its own error variant, not a regex on text; the outcome stays `succeeded` |
| `EffectWorker.ts:1061-1062` | effects that own a starting run get a limit too: after 10 attempts the run fails with the last error |
| `EffectWorker.ts:774` | every effect has a time limit; turns are limited until they have started, not while they run |
| `EffectWorker.ts:1147` | no poll. A missed wakeup is a bug to find |
| `Orchestrator.ts:19143-19152` | a command id reused by a different command type is an error |
| `Orchestrator.ts:19165-19172` | kept: resending `queue.resume` or `queued-run.start` repairs a lost follow-up, but never starts a run twice |
| `Orchestrator.ts:19436` | kept: recordings contain it |
| `Orchestrator.ts:20009` | the caller says so in a field instead of in the id |
| `Orchestrator.ts:1968` | cleared when the run ends |
| `Orchestrator.ts:20102-20117` | derived from the stored rows after a restart |
| `EventSink.ts:341` | bounded, see section 3 |

Where a decision changes a recorded result, the test says which case and why.

Also decided:
- Attention has a fifth kind, `cleared`: a request the client was told about is answered elsewhere, or
  the thread was opened elsewhere. It is sent only for items this subscriber has received and not cleared.
- Runs on SSH servers: the PC's server passes their attention items on, under the server's name. The
  phone keeps its one connection. This is a later package; leave room for an origin in the item.
- The heartbeat of a background connection is chosen by the client (`vanish-rpc` gets this option).
- Managed policy and its runtime mode ceiling are gone: one user, one PC.
- Remote delegated tasks stay, between the user's own servers and without link tokens. Not in the
  first packages: keep the records and commands, leave the transport out.
- `Facts` or the thread rows must say whether a run is held until a usage limit resets
  (`held_for_limit_reset` in `vanish_settings::cleanup::Host`). Package D ports that rule. If it were
  always false, cleanup could remove a worktree that a resumed run still needs.
- GitHub is only the small part (DECISIONS.md). Pull request links, watches, their reactions and the
  chat's pull request state stay. No orchestration command or outbox effect served only the pull
  request or issue pages, so none goes. Thread issue links are dropped, with `thread.issue.link` and
  `unlink`. The recordings still hold them; the loader takes them out.
- A chat the other program has open is continued in a copy: `ImportedThread::fork` is stored beside the
  origin, `OpenSession::fork_native_session` tells the bridge, and the flag is cleared when the copy's
  native id is stored (packages A, E, F). The original session is never written to.
- Imported chats: package A adds one transaction that writes a finished thread from another program
  (`vanish-orca`): its project, thread, runs, messages, items and the provider's native session id,
  marked with its origin so that a repeated import updates instead of doubling.

## 7. Work packages

First, one worker, about 1,500 lines: package 0, `model`. It fixes `Command` (contracts'
`OrchestrationV2Command` plus the server-only commands, which `vanish-contracts` does not have),
`EffectRequest`, the attention item, lanes, `Commit`, `StoredEvent` use, `Clock`, `IdSource`, `Facts`, the `store` signatures
(`commit`, record reads, a test loader for recorded `state` rows), and `ProviderSession`/`Update`.
Errors keep today's tag and message; recordings compare both.

| # | Package | Modules | Rust lines | Proved by |
|---|---|---|---|---|
| A | storage | `store`, `ids` | 7k | `writes` (rewritten events), `projections` (apply), `outbox` (enqueue, claim, retry) |
| B | reading and streaming | `read`, `streams`, attention | 10k | `projections` (reads), `streams`; attention has no recording, so B writes its own tests |
| C | decisions on one thread | `decide` for messages, queue, runs, requests, stop, thread metadata; `dispatch` | 13k | `decisions` for those commands |
| D | decisions across threads, reactions, recovery | delegation, fork and merge, handoff, provider switch, settlement, `react`, `recovery` | 11k | `decisions` (delegated_task, fork, handoff, switch, settle), `writes` |
| E | effects | `effects` | 8k | `outbox`, `execute` |
| F | providers | `sessions` and the three bridges | 11k | `ingest`; `vanish-claude/tests/fixtures/adapter`, `vanish-codex/tests/fixtures/ts` |

Order: 0, then A, C, D and F at once. A delivers the state loader in its first days, since C and D
need it to run recordings. B and E start against package 0's signatures and finish after A commits.
C and D share `decide`: C owns the plan builder and the queue helpers, D calls them.
Line counts are estimates from the TypeScript size, not measurements.

How to replay: load `state` rows into an empty store (table names are today's, see `tests/record/README.md`), set the clock to `now`, hand out `ids` in order by kind, answer from `asked`, run, compare
`out`. Do not edit a fixture to make a test pass.
