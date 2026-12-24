# vanish-codex

The client for the official `codex app-server`, and OpenAI's Sign in with ChatGPT for apps.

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
- `ChatGptSignIn` and `use_chatgpt_plan`, written from
  <https://developers.openai.com/siwc/token-sharing-open-source>. Tokens are kept with DPAPI
  on Windows and in owner-only files elsewhere. A Codex process reads its token once, so
  restart and resume it before the expiry `access_token` returns.
- `protocol`: types generated from the schema of codex-cli 0.179.0
  (`cargo run --example gen_protocol`).

## What is missing or differs

- The managed token broker, CLIProxyAPI and direct vendor calls are not ported.
- Left to the orchestrator: per-thread MCP server config (pass it in `Config::raw`), goals,
  capacity and late-interrupt retries, stop confirmation and force stop, context restore
  after compaction, subagent cards, project-level MCP approvals, notices for background
  commands.
- Installing and updating the Codex CLI is not ported.
- ChatGPT sign-in has only run against a fake OpenAI, never the real one.

## Proof

`cargo test -p vanish-codex`: 26 recorded transcripts replayed against the items and turns they
must give (`tests/fixtures/projected`), pure functions against recorded answers
(`tests/fixtures/functions`), and connection, revert, home layout and sign-in cases.

## TypeScript it replaces

- `packages/effect-codex-app-server`
- `apps/server/src/provider`: `CodexProvider.ts`, `CodexMcpElicitation.ts`,
  `CodexThreadRevert.ts`, `CodexCliAuth.ts`, `CodexChatGptAuth.ts`,
  `codexUsageLimits.ts`, `codexLaunchArgs.ts`, `Drivers/CodexHomeLayout.ts`
- The protocol and event mapping of `apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts`
