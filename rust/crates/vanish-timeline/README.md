# vanish-timeline

Turns a chat (projected turn items, runs and the rest of a thread projection, client state, settings) into the
flat list of rows the chat view draws, and keeps that list up to date while the chat streams. Plain Rust, no UI,
no Markdown rendering, English only. One `Timeline` per open chat.

| Module | What it does |
| --- | --- |
| `timeline`, `input`, `row` | the stateful list, what it is told besides the turn items, the row types |
| `entry`, `message`, `work`, `subagent`, `thought` | what one turn item says: a message, a line of work, a card, or nothing |
| `tool` | what a tool call did, its command line and its output; names and labels of Vanish's own tools |
| `folds`, `retained`, `summary`, `rows` | groups entries into turns, hides what a settled turn folds away, makes the rows |
| `state` | whether the chat works, what a rewind goes back to, background work |

## How it stays incremental

The chat is split before prompts that no run spans, and each part keeps its rows. Text appended to a streaming
answer swaps that row's item. A thought, plan or running call that changes, with its state the same, rebuilds its
part only. Anything else (a new item, a state change, the context, the view) walks the chat again and rebuilds the
parts that differ; what arrives together goes between `begin` and `finish` and walks it once. An unchanged row
keeps its `Arc`; `Update` says what to remove, insert and draw again, in that order.

## Tests

- `tests/rows.rs`: row by row against recorded rows (`tests/fixtures/rows.jsonl.gz`), on the chats of
  `vanish-core/tests/fixtures/projections.jsonl.gz` and on hand-written chats for the kinds and tools the
  recordings do not reach, with cuts where the last run is still working, every tool call setting and every fold
  open. Also background work, working state and clock formats. What a recorded row has beyond what the app shows is
  left out. The recorded clock times are in the zone Europe/London.
- `tests/incremental.rs`: randomized streaming, output, moves, reloads, toggles, settings and client changes; after
  every step the rows equal those computed from scratch and applying the `Update` gives exactly them.
  `TIMELINE_ROUNDS=60` with `--release` searches longer.
- `tests/setup.rs`: where the card of a new worktree stands, case by case.
- `examples/bench.rs`: speed and memory on 2,000 messages (`cargo run --release --example bench`).
  Opening includes copying the projected items and context through to reading the first row.
  The benchmark also reports the copy time alone and the mean allocations per open.

The recordings have no pull request rows. Hand-written calls check GitHub links in `tests/rows.rs`
and Gitea links with a port and base path in `src/tool/own.rs`.
