# vanish-usage

The usage screen.

## What it covers

- `Usage::summary`: tokens and cost by day or hour from the transcripts of Claude Code and Codex
  and the databases of Antigravity, for the accounts the user allowed. Accounts that share a
  folder or history are counted once. Only new bytes are read; the scan cache survives restarts.
  Nothing runs between requests, except a price table refresh that a request started.
- `Usage::thread`: what one chat and its subagents used. It reads only what is new of their own
  transcripts, and nothing while an agent works in the chat.
- `Usage::refresh_rates`, `Usage::record_sample`.

The server gives it a `Host`: the settings, the stored Codex turns (service tier of older
rollouts), and which sessions belong to which chat.

## Not here

- The limits of the accounts (`vanish-providers`).
- Stored summaries and partial "refreshing" answers: the first read after a restart waits for
  the scan of what changed.

## Proof

`tests/parity.rs` replays `tests/fixtures/cases.json` and compares with the recorded answers.
`tests/measure.rs` is ignored by default.
