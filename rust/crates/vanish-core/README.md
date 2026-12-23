# vanish-core

The orchestration core: commands come in, events and effects come out, one SQLite file holds the
state. `DESIGN.md` is the design; this page says what exists.

## What is here (package 0)

- `model`: the shared types. Commands (`Command`, `ProjectCommand`), events (`EventMeta`,
  `EventBody`), effects and outbox rows, commit and write requests, `Facts`, errors with today's
  tag and message, the provider traits and `Update`, the attention item. Contract types are used
  as they are.
- Every module of DESIGN.md section 1, with the signatures other modules call. Bodies are
  `todo!` and name their package.
- `testing` (feature `testing`): reads the recordings in `tests/fixtures` into the crate's types
  and compares a result with its recording (`compare`, `diff`).

## What is missing

Everything that does work: storage, reading and streaming, decisions, reactions, recovery,
effects, sessions and the three provider bridges. Nothing runs yet. Project commands have types
and a signature but no recording.

## Replaces

`apps/server/src/orchestration-v2` (without `legacy/`), provider-core's `IdAllocator.ts` and
`ProviderAdapter.ts`. Which module replaces which file is in DESIGN.md section 1.

## Implementing a package

Fill in your modules and remove their `#![allow(unused_variables, dead_code)]`. Do not change
another package's files or `lib.rs`. Where your work needs a new shared type, add it to `model`.

- A decides nothing: `Store::transact` runs a closure that reads, decides and commits in one
  transaction, and publishes after it. A's `commit` and `write` call B's `read::apply_derived`
  and `streams::attention::record`.
- C and D share `decide`. `decide::decide` routes each command to a module; D reuses C's
  commands by calling that module's `decide`, and uses `PlanBuilder` and the `queue` helpers.

## Recordings

- `tests/loader.rs` reads every case of every fixture and writes it back. It lists the only
  differences: decoding defaults of `vanish-contracts` and a few values TypeScript tests planted.
  Rows that are `{}` or `{"obsolete":true}` are test placeholders and are left out.
- `tests/completeness.rs` lists, per command type, what a state does not hold. A state is a full
  dump of the test's database except receipts and the event log, so a replayed command id has no
  receipt, and many threads have no project row because their test never made one.
- Settings rows hold spans as `{"value":{"_tag":"Millis"}}`; the loader turns them into numbers.
  The `managedPolicy` of a case is ignored: there is no managed policy any more.

Build and test: `cargo test -p vanish-core` (the tests turn the `testing` feature on).
