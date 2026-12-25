# vanish-ansi

The fold of command output into what a terminal would show, shared by the server, the chat rows
and the app. Its only dependency is `unicode-width`.

## What it covers

- `TerminalScreen`: the server's live tail (`append`, `format`, `resume_text`, `truncated`).
  CR, LF, BS, tabs, cursor moves, erase, insert, delete, scroll, REP, saved cursor, SGR with 256
  and RGB colors, and sequences split across chunks.
- `TerminalOutput`: the viewer's fold, a screen plus its current text. For a replace frame start
  from a new one; call `mark_truncated` before `append` when the frame says so.
- `normalize`, `plain_text`, `spans` (runs of `Pen` and text) and `Pen::style`, which draws them
  with `DARK_PALETTE`.

Budgets count UTF-16 code units, as clients do. There is no wrapping, only the last 64 lines are
cursor-addressable, and lines and runs are bounded. A line is a deque of cells indexed by column, so
no append rescans the scrollback.

## Differences from the original

The recordings leave these out. Character widths and detached marks come from `unicode-width`, not
from the original's Unicode classes:

- Spacing combining marks (Mc, such as Devanagari vowel signs) take one column, not none.
- Hangul vowel and trailing jamo take none, so decomposed Hangul is two columns per syllable.
- A few code points differ (U+115F, U+17A4, U+17D8, U+2D7F, U+A8FA, some format controls), as do
  code points assigned in a newer Unicode than one of the two knows.

Also: marks written in a pen of their own do not count toward the 2,048 runs of a line; a tail
budget above `MAX_TAIL_CHARS` (1 MiB units) is held to it; `spans` does not repeat text before an
unterminated `ESC[`, which formatted output never contains.

## Tests

`tests/recorded.rs` replays `tests/fixtures/terminal_output.jsonl.gz`: generated and typical
command output with what must become of it.
`tests/robustness.rs` covers random input and floods, and has an ignored speed measurement.
