# vanish-ansi

The fold of command output into what a terminal would show, shared by the server, the chat rows
and the app. It replaces the screen part of the TypeScript `packages/shared/src/terminalOutput.ts`.
Its only dependency is `unicode-width`.

## What it covers

- `TerminalScreen`: the server's live tail (`append`, `format`, `resume_text`, `truncated`).
  CR, LF, BS, tabs, cursor moves, erase, insert, delete, scroll, REP, saved cursor, SGR with 256
  and RGB colors, and sequences split across chunks.
- `TerminalOutput`: the viewer's fold, a screen plus its current text. For a replace frame start
  from a new one; call `mark_truncated` before `append` when the frame says so.
- `normalize`, `plain_text`, `spans` and `lines` (runs of `Pen` and text), `Pen::style` with the
  two palettes.

Budgets count UTF-16 code units, so cut points match the TypeScript. There is no wrapping, only
the last 64 lines are cursor-addressable, and lines and runs are bounded as before. A line is a
deque of cells indexed by column, so no append rescans the scrollback.

Not ported: the notebook helpers (`terminalOutputCollapseRedraws`, `terminalOutputReplayLineEdits`,
`stripSavedOsc`, `beforeCanceledEscapes`), which do not fold command output.

## Accepted differences

Character widths and detached marks come from `unicode-width`, not the TypeScript's Unicode
classes:

- Spacing combining marks (Mc, such as Devanagari vowel signs) take one column, not none.
- Hangul vowel and trailing jamo take none, so decomposed Hangul is two columns per syllable.
- A few code points differ (U+115F, U+17A4, U+17D8, U+2D7F, U+A8FA, some format controls), as do
  code points assigned in a newer Unicode than the other side knows.

Also: marks written in a pen of their own do not count toward the 2,048 runs of a line; a tail
budget above `MAX_TAIL_CHARS` (1 MiB units) is held to it; `spans` does not repeat text before an
unterminated `ESC[`, which formatted output never contains.

## Tests

`tests/typescript.rs` replays what `tests/record/record.mjs` recorded from the TypeScript; the
script's arguments and `RECORD_TOKENS` make wider runs, read through `VANISH_ANSI_FIXTURE`.
`tests/robustness.rs` covers random input and floods, and has an ignored speed measurement.
