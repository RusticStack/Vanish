# Recordings

What the program Vanish was ported from did with the same input. Each file is gzip JSON lines:
`{"k":"row","id","table","row"}` lines hold repeated values once, `{"k":"case",...}` lines refer to
them by id, and `test` names the test a case came from. The code that made them is gone, so a
recording is only changed together with a decision to behave differently.

| File | Cases | A case holds |
|---|---|---|
| `decisions` | 1224 | `command`, `now`, `state` (rows before), `settings`, `managedPolicy`, `ids` (in the order handed out, with kind and input), `asked` (answers from outside the store), `out` (`receipt`, `events`, `effects`, `cancelEffects`, `error`, and `rewritten`: events the commit changed). `replay: true` marks a repeated command id |
| `commands` | 71 | the same, for handoff requests, undelivered answers, pin order and the small thread commands |
| `projects` | 57 | project commands: `command`, `projects`, `now`, `out` (`event` or `error`) |
| `output` | 176 | an output schema: `schema`, `problem`, `results` (`json` handed in, `rejection` or null) |
| `writes` | 264 | writes no command asked for (reactions, turn start, finalization, recovery): `from`, `method`, `state`, `guard`, `events`, `effects`, `rewritten`, `committedCount` |
| `ingest` | 505 | one provider event: `state`, `input`, `now`, `ids`, `out.stored` or `out.error` |
| `execute` | 177 | one effect run: `effect`, `willRetry`, `now`, `outcome`, `commands` it sent |
| `outbox` | 138 sequences, 7243 operations | per database, every outbox call in order: `op`, `args`, `result`, the whole table afterwards, and for claims the delegated turns (`turns`) the filter looks at. Shows lane order, retries, cancel and restart |
| `projections` | 251 | `batches` to apply in order, then `reads`: per thread `snapshot`, `window`, `shell`, `history` pages, `timeline`, `find`; then `search`, `shell`, `olderSettled` |
| `streams` | 84 | `scenario` (index of the projections case), `steps` (batches applied, items each subscription had then), `subscriptions` (`name`, `input`, `items`): thread, bounded thread, shell, and resumes |
| `recovery` | 430 | `events` and `effects` (the state a lost process left, written by hand), `settings`, and per step what it did (`do`, `wait` in ms): `result` (the counts, the claimed effect, or the commands a continuation sent), the `events` it wrote, all `effects` after it, and the threads that still count as `unfinished`. Event ids are random |
| `launches` | 400 | random sequences of starts of delegated tasks and what was let through |
| `acp_adapter`, `codex_adapter` | 100, 194 | everything a provider bridge was given and did, in order: calls, messages of the agent, prompts, answers, updates. Two answers of `acp_adapter` are changed: an agent that is no process has no exit code, and the stop reason `refusal` of Antigravity is a used-up quota |

## Not covered

- Commands in no case: `notification.delivery.accept`, `subagent.stop`, `queued-run.reorder`,
  `thread.merge_back`, `thread.interrupt.unresponsive`.
- An effect in none: `provider-session.apply-model-selection` (17 of 18 have one).
- `decisions` misses events that only reactions or providers write (`checkpoint.captured`,
  `provider-session.*`); `writes` and `projections` have them.
- Several commands have only one or two cases (`thread.mark-unread`, `thread.unsnooze`,
  `prepared-run.retry`, `thread.interaction-mode.set`, `checkpoint.rollback.fail`, ...).
- No crash in the middle of a commit and no two processes; restart appears only as
  `reconcileAfterProcessLoss` and recovery writes.

## Things to know when replaying

- The clock is one reading per decision or ingest call. Other records use the test's clock.
- Test paths are rewritten to `/rec` and the repository to `/repo`. A value hashed from a path
  (some checkpoint and folder keys) keeps the hash of the original path.
- A decision's `state` leaves out event log, search and count tables. Table names have no
  `orchestration_v2_projection_` prefix.
- Some decisions still name a provider Vanish does not have as the second one of a switch.
- Recorded, but not replayed, because Vanish does not have them: the commands `thread.issue.*`,
  `link_request.record`, `thread.link-origin.adopt`, `thread.tag.set` and
  `thread.tool-overrides.set`, and the `olderSettled` reads of `projections`. The members in `GONE` of
  `src/testing.rs` are taken out of all of them.
- In `projections` a project row is added when a test never made one (`event:replay-project:*`), since
  search joins it. "Thread not found" reads are real: some threads have events but no `thread.created`.
- `outbox` rows carry `lease_owner`; the Rust schema has no such column.
- Some of the tests failed while they were recorded (Windows paths and symlinks, git, timing). Their
  captured calls are kept: each is a real input and output of the code.
