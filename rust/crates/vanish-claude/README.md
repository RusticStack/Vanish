# vanish-claude

Claude Code through Anthropic's **unmodified** `@anthropic-ai/claude-agent-sdk` (pinned in
`worker/package.json`), hosted in one small worker process and driving the user's installed
`claude`. Signing in, tokens and every request to Anthropic are that program's. This crate reads
no login file and makes no network request.

## Setup and tests

```sh
cd worker && npm ci        # 5.6 MB; .npmrc leaves out the bundled claude binaries and peer copies
cargo test -p vanish-claude
```

Tests need `node` on `PATH`. `tests/replay.rs` plays 38 recorded Claude transcripts through the
worker with a fake SDK. 37 are compared item by item with what the TypeScript adapter made of them
(`tests/fixtures/adapter`, recorded by `tests/record/adapter.mjs`); the restart one is checked for
what the adapter's own restart test checks. No test starts `claude` or reads a real account.

## Shipping it

```sh
node worker/ship.mjs win-x64 worker/dist/win-x64/claude     # or linux-x64, linux-arm64
```

makes the folder `claude` that belongs beside the server program: the official Node.js 24.24.0
binary (checked against the SHA-256 in the script) with its licence, the worker, and Anthropic's
package as npm unpacks it. `WorkerConfig::installed` finds it there. 97 MB on Windows and 133 MB on
Linux x64, about 24 and 30 MB compressed with xz; 38 MB of private memory while a chat is open.
Linux needs glibc 2.28 or newer. Packing on Windows loses the executable bit of `node`: set it when
the Linux package is made. To run the tests with the shipped Node, set `VANISH_TEST_NODE` to it.

This app is for its owner's own devices and accounts. Before it is shared with others it needs
Anthropic's approval, or API keys only: "Unless previously approved, Anthropic does not allow third
party developers to offer claude.ai login or rate limits for their products, including agents built
on the Claude Agent SDK." (https://code.claude.com/docs/en/agent-sdk/overview, read 2026-12-23)

## What it covers

- Worker: started on first use, shared by all sessions and accounts, stopped when idle, replaced
  after a crash. No session can stop another or the worker.
- Flow control per session: 1 MiB in flight. The SDK queues the CLI's output without bound whether
  it is read or not, so the worker drains it into a 32 MiB backlog and ends a session that exceeds
  it. Asks, results, cancels and the end of a session are never held back.
- Sessions: new, resume (also at a message), fork, continue, interrupt, steer, the SDK's public
  controls, permissions, questions, plans, elicitation, dialogs, hooks, in-process MCP servers.
- Events: text, thinking, tool calls with MCP display names, subagents (model, effort, resumed
  after a restart), workflow progress, background tasks, todos, context use, limits (naming the
  model), compaction, retries, notices, end of turn. Unknown messages are reported.
- A CLI that leaves a request unanswered for 10 minutes; why auto mode is off; commands, skills,
  plugins, models and agents (`Claude::catalog`).
- Accounts: one folder each (`CLAUDE_CONFIG_DIR`), or an API key. Sign-in (here or on another
  device), sign-out and status through `claude auth`.
- Attachments within one request's limits, freed by compaction; finding `claude` on Windows.

## Private files read (`src/transcripts.rs` only; never login files)

- `<config>/projects/**/*.jsonl`, for usage history: `type`, `timestamp`, `requestId`, `sessionId`,
  `costUSD`, `message.id`, `message.model`, `message.usage.{input_tokens, output_tokens,
  cache_read_input_tokens, cache_creation_input_tokens, output_tokens_details.thinking_tokens,
  cache_creation.ephemeral_1h_input_tokens, speed, iterations}`.
- `<config>/projects/*/<session>/subagents/agent-<task>.jsonl`, for a subagent's effort: `type`,
  `isMeta`, `isApiErrorMessage`, `effort`.

`src/modes.rs` also reads `<config>/remote-settings.json`.

## Missing or different, and what the user notices

The SDK's private control requests and hidden `getSettings` are not used:

- MCP servers that need a sign-in cannot be signed in from the app; use `/mcp` in a terminal.
- MCP app widgets cannot call tools, and permission rules cannot be listed.
- No summary is prepared in the background; Claude Code compacts by its own rules.
- Skills turned off do not appear at all, and skills show no scope, file path or "only you can
  run it" mark.

Also:

- Usage limits are only what Claude Code reports; no reset credits, no CLIProxyAPI.
- Workflow members' own transcripts are not followed: no member replies or effort.
- A hung CLI is closed without trying an interrupt first. The next message resumes.
- Attachments sent while a turn runs are not counted again after a compaction.
- A turn that another session or a background task starts shows when the CLI runs it, not after
  the user's queued turn.
- Orchestration (approval policy, queueing, rollback, skill dispatch, `/goal`, app context),
  updates, install and gateway-specific limit texts are not here.
- Only tested on Windows.

## Replaces

`orchestration-v2/Adapters/ClaudeAdapter.ts` (the provider half), `ClaudeStdio.ts` spawning,
`ClaudeModeAvailability.ts`, `claudeWorkflowProgress.ts`, `provider/ClaudeAuth.ts`,
`provider/Drivers/{ClaudeHome,ClaudeExecutable,claudeUsage}.ts`, the listing in `ClaudeSkills.ts`.
