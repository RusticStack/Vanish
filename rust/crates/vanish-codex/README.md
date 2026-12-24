# vanish-codex

The client for the official `codex app-server`.

## What it covers

- Starting and stopping the process, launch arguments, one-line-per-message JSON-RPC, errors
  with the reason from stderr. Every queue, line and pending-request count is bounded.
- Threads: start, resume, fork, name, archive, compact, read, revert. Turns: start, steer,
  interrupt (with background terminal cleanup).
- Events (`Codex` sends commands, `Events::next` yields them): text, reasoning, plans, todos,
  tool calls, approvals, questions, MCP elicitations, token usage, usage limits, errors, end
  of turn. Permission modes and "allow for this session".
- Models, skills and `€` mentions, usage limits and reset credits.
- Account: Codex's own sign-in (`account/login`: browser, device code or an API key the user
  types in), sign-out. Codex stores tokens and keys; this crate never opens `auth.json`.
- One `CODEX_HOME` per account with shared history (`HomeLayout`). Switching is the user's
  action.
- `protocol`: types generated from the schema of codex-cli 0.179.0
  (`cargo run --example gen_protocol`).

## What is missing

- There is no managed token broker, no CLIProxyAPI and no direct call to the vendor.
- Left to the orchestrator: per-thread MCP server config (pass it in `Config::raw`), goals,
  capacity and late-interrupt retries, stop confirmation and force stop, context restore
  after compaction, subagent cards, project-level MCP approvals, notices for background
  commands.
- Installing and updating the Codex CLI is in `vanish-providers`.

## Proof

`cargo test -p vanish-codex`: 26 recorded transcripts replayed against the items and turns they
must give (`tests/fixtures/projected`), pure functions against recorded answers
(`tests/fixtures/functions`), and connection, revert and home layout cases.
