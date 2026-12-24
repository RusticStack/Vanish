# vanish-usage

The usage screen and the limits of the accounts.

## What it covers

- `Usage::summary`: tokens and cost by day or hour from the transcripts of Claude Code and Codex
  and the databases of Antigravity, for the accounts the user allowed. Accounts that share a
  folder or history are counted once. Only new bytes are read; the scan cache survives restarts.
  Nothing runs between requests, except a price table refresh that a request started.
- `Usage::refresh_rates`, `Usage::limit_sources`, `Usage::record_sample`.
- `limits`: the allowance as Claude Code and Codex report it (their rate-limit messages and
  calls), and the merge of probes with streamed updates.

The server gives it a `Host`: the settings, the stored Codex turns (service tier of older
rollouts) and secret values.

## Not here

- CLIProxyAPI sources: the settings only know HTTP sources.
- Claude reset credits, and Antigravity's limits (`agy usage` needed the token file;
  `agy acp` reports none).
- Stored summaries and partial "refreshing" answers: the first read after a restart waits for
  the scan of what changed.
- The exhausted-window checks used by chats and text generation: they belong to the core.

The transcript reading in `vanish-claude` (`usage_history`) does part of this and can go.

## Proof

`tests/parity.rs` replays `tests/fixtures/cases.json` and compares with the recorded answers.
`tests/measure.rs` is ignored by default.
