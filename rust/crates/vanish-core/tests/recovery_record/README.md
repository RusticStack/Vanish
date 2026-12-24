# Recording of the restart recovery

`../fixtures/recovery.jsonl.gz` is what the unmodified `ProviderRuntimeRecoveryService.ts` and
`RestartContinuation.ts` did with every state in `states.ts`, each recovered in five ways (a crash, a
planned restart, one a day later, a crash while stopping, and four restarts before the prompt was
sent). `../recovery.rs` replays it.

From `apps/server` of a checkout with `node_modules`, with `HOME`, `USERPROFILE`, `T3CODE_HOME` and `TEMP`
pointing at an empty folder:

```
VANISH_TS_ROOT=<checkout> VANISH_CACHE_DIR=<empty folder> VANISH_RECOVERY_OUT=<fixtures>/recovery.jsonl.gz \
  node node_modules/vite-plus/bin/vp test run --config <this folder>/vite.config.ts
```

A case holds `events` and `effects` (the state), `settings`, and per step what it did (`do`, `wait` in ms):
`result` (the counts, the claimed effect, or the commands a continuation sent), the `events` it wrote,
all `effects` after it, and the threads that still count as `unfinished`. Event ids are random.

The states are written by hand, not left by a real crash.

`launches.test.ts` writes `../fixtures/launches.jsonl.gz` the same way (`VANISH_LAUNCHES_OUT`, and
`launches.test` after the command to run only it): random but repeatable sequences for the unmodified
`DelegateLaunches.ts`, replayed by `src/effects/launches/tests.rs`.
