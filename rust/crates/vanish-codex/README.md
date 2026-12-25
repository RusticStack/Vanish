# vanish-codex

The client for the official `codex app-server`.

## What it covers

- Starting and stopping the process, launch arguments, one-line-per-message JSON-RPC, errors
  with the reason from stderr. Every queue, line and pending-request count is bounded.
- Threads: start, resume, fork, name, archive, compact, revert. Turns: start, steer, interrupt.
  Background commands: list, stop.
- Events (`Codex` sends commands, `Events::next` yields them): approvals, questions, MCP
  elicitations, the end of a sign-in. Permission modes and "allow for this session". The text and
  the tool calls of a turn are read from the server's own messages (`Events::with_messages`) in
  `vanish-core` (`sessions/codex`).
- Models, skills and `€` mentions, usage limits and reset credits.
- Account: Codex's own sign-in (`account/login`: browser, device code or an API key the user
  types in), sign-out. Codex stores tokens and keys; this crate never opens `auth.json`.
- One `CODEX_HOME` per account with shared history (`HomeLayout`). Switching is the user's
  action.
- `protocol`: the parts of codex-cli 0.179.0's messages that are read here, kept by hand. A newer
  CLI prints its schema with
  `codex app-server generate-json-schema --experimental --out <dir>`; give it an empty `CODEX_HOME`.

## What is missing

- Left to the orchestrator: per-thread MCP server config (pass it in `ThreadOptions::config`),
  goals, capacity and late-interrupt retries, stop confirmation and force stop, context restore
  after compaction, subagent cards, project-level MCP approvals, notices for background
  commands.
- Installing and updating the Codex CLI is in `vanish-providers`.

## Proof

`cargo test -p vanish-codex`: 26 recorded transcripts replayed (every frame the client writes, and
what it asks the user: `tests/fixtures/projected`), pure functions against recorded answers
(`tests/fixtures/functions`), and connection, revert and home layout cases.
