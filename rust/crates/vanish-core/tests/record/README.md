# Recordings of the TypeScript core

The fixtures in `../fixtures` are what the unmodified TypeScript code did while its own tests ran.
Nothing under `apps/` or `packages/` is edited: `vite.config.ts` splices calls to `hooks.ts` into
a few modules as they load, and fails loudly when an anchor text is gone.

## Making them again

Run everything with `HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `T3CODE_HOME` and `TEMP` pointing at an
empty folder. From `apps/server`:

1. `VANISH_RECORD_DIR=<raw> vp test run --config <this folder>/vite.config.ts <test files>`, a few files
   at a time with a timeout (the core's tests, the files that import orchestration-v2, and `replays/`).
2. `node post.mjs <raw> ../fixtures <scenarios.jsonl>` (from this folder).
3. `VANISH_SCENARIOS=<scenarios.jsonl> VANISH_FIXTURES=<fixtures> vp test run --config <this folder>/replay.config.ts core.replay`
4. `node coverage.mjs ../fixtures <contracts>/orchestrationV2.ts <core>/EffectOutbox.ts`

`projects.jsonl.gz`: `node projects.mjs <TypeScript checkout> ../fixtures`. `commands.jsonl.gz`: step 1 with
`commands.config.mts` and `commands.record`, then step 2 into an empty folder, and its `decisions.jsonl.gz`
is the file. `output.jsonl.gz`: `node output.mjs <TypeScript checkout> ../fixtures`.

## Format

Each file is gzip JSON lines. `{"k":"row","id","table","row"}` lines hold repeated values once;
`{"k":"case",...}` lines refer to them by id. `test` names the TypeScript test file a case came from.
Table names are today's without the `orchestration_v2_projection_` prefix.

| File | Cases | A case holds |
|---|---|---|
| `decisions` | 1224 | `command`, `now`, `state` (rows before), `settings`, `managedPolicy`, `ids` (in the order handed out, with kind and input), `asked` (answers from outside the store), `out` (`receipt`, `events`, `effects`, `cancelEffects`, `error`, and `rewritten`: events the commit changed). `replay: true` marks a repeated command id |
| `commands` | 71 | the same, for commands no test of the server sends: handoff requests, undelivered answers, pin order, and the small thread commands |
| `projects` | 57 | project commands: `command`, `projects`, `now`, `out` (`event` or `error`) |
| `output` | 176 | an output schema: `schema`, `problem`, `results` (`json` handed in, `rejection` or null) |
| `writes` | 264 | writes no command asked for (reactions, turn start, finalization, recovery): `from`, `method`, `state`, `guard`, `events`, `effects`, `rewritten`, `committedCount` |
| `ingest` | 505 | one provider event: `state`, `input`, `now`, `ids`, `out.stored` or `out.error` |
| `execute` | 177 | one effect run: `effect`, `willRetry`, `now`, `outcome`, `commands` it sent |
| `outbox` | 138 sequences, 7243 operations | per database, every outbox call in order: `op`, `args`, `result`, the whole table afterwards, and for claims the delegated turns (`turns`) the filter looks at. Shows lane order, retries, cancel and restart |
| `projections` | 251 | `batches` to apply in order, then `reads`: per thread `snapshot`, `window`, `shell`, `history` pages, `timeline`, `find`; then `search`, `shell`, `olderSettled` |
| `streams` | 84 | `scenario` (index of the projections case), `steps` (batches applied, items each subscription had then), `subscriptions` (`name`, `input`, `items`): thread, bounded thread, shell, and resumes |

## Not covered

- Commands in no case: `notification.delivery.accept`, `subagent.stop`, `queued-run.reorder`,
  `thread.merge_back`, `thread.interrupt.unresponsive`.
- Effect in none: `provider-session.apply-model-selection` (17 of 18).
- Per file, `coverage.mjs` prints the full lists. `decisions` misses events that only reactions or
  providers write (`checkpoint.captured`, `provider-session.*`); `writes` and `projections` have them.
- Several commands have only one or two cases (`thread.mark-unread`, `thread.unsnooze`,
  `prepared-run.retry`, `thread.interaction-mode.set`, `checkpoint.rollback.fail`, ...).
- Attention notifications: new behavior, nothing to record.
- No crash in the middle of a commit and no two processes; restart appears only as
  `reconcileAfterProcessLoss` and recovery writes.

## Things to know when replaying

- The clock is one reading per decision or ingest call. Other records use the test's clock.
- Test paths are rewritten to `/rec` and the repository to `/repo`. A value hashed from a path
  (some checkpoint and folder keys) keeps the hash of the original path.
- A decision's `state` leaves out event log, search and count tables. Cases whose state had more than
  1500 rows were not kept.
- Cases with dropped providers in provider events, guest links and other issue trackers were removed.
  Some decisions still name a dropped provider as the second one of a switch.
- In `projections` a project row is added when a test never made one (`event:replay-project:*`), since
  search joins it. "Thread not found" reads are real: some threads have events but no `thread.created`.
- `outbox` rows carry `lease_owner`; the Rust schema has no such column.
- Ten scenarios did not replay (five have no thread events, five append the same event twice).
- Some TypeScript tests failed while being recorded (Windows paths and symlinks, git, timing, query
  counts). Their captured calls are kept: each is a real input and output of the code. Which
  failures also happen without the hooks was not checked, apart from those known before.
