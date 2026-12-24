# vanish-mcp

The tools Vanish gives to the agents of Claude Code, Codex and Antigravity, as one MCP server at
`POST /mcp`. Replaces `apps/server/src/mcp` with its `toolkits/`, except what is listed below.

## Use

- Make one `Mcp` from `Services` and give every request to `/mcp` to `Mcp::handle`. The door in
  front of it must check the header `x-vanish-app` and refuse a browser's `Origin`.
- Implement `host::Host`: what the tools need besides the other crates.
- Make one `sessions::ChatSessions` before the provider accounts, give it to their bridges, and
  `connect` it once the `Mcp` exists; until then sessions wait. `report_to` tells which of the
  user's servers did not start.
- A server that listens on a Unix socket only (a computer reached over SSH) answers `Host::bridge`;
  its programs then start `vanish mcp-bridge`, which is `bridge::run`.
- `user_tools::list` answers the RPC method `tools.list`.

## How it works

- `src/tools.json` holds the names, texts and argument schemas, one tool per line. Models were
  evaluated with these texts: change one only together with the evals.
- Nothing is kept per session. A bearer token, signed with a key of this server run, says which chat
  and which account a call comes from.
- An agent may do what its chat may: with full access everything the user may, else nothing in a
  chat with more rights than its own.
- A command's id is made from the caller and its `clientRequestId`, so a repeated call does nothing
  a second time. A change goes on when the caller stops waiting.
- An answer that takes longer than five seconds becomes an event stream with signs of life, because
  programs give up on a silent connection.
- Claude Code and Codex search the full list themselves. Codex gets `delegate_task` and
  `vanish_thread_wait` directly by a second registration (`x-vanish-direct-tools: 1`). Antigravity
  puts every tool it lists into the prompt, so it lists five and reaches the rest with
  `tool_search` and `tool_call` (`x-vanish-tool-exposure: deferred-proxy`).

- The bridge passes each message on stdin to the socket and each answer to stdout. It keeps no
  state, reads the chat's token from its environment, where other users cannot see it, and ends
  with its input; calls that still wait are cancelled then.

## Later

`preview_*`, `html_preview`, `html_render`, `device_*`; other machines (`environmentId` and
`vanish_environment_link*`, `vanish_thread_handoff`); signing in to the user's MCP servers for the
agents (the gateway). `user_tools` hands these servers to the programs as they are.

## Different from the TypeScript server

- Gone: issues, pull request tools other than linking and watching (agents use `gh`), review
  guide, themes, widgets, broadcast, voice, outside clients with sign-in, the store of workflows.
- Tools are named `vanish_*`. Output schemas are not listed: they were two thirds of the list.
- `vanish_thread_search` finds a chat by whole words and parts of them, without the app's typo
  matching and without weighing how often a chat is used.
- No protocol session: a call without `MCP-Session-Id` is answered.
- `tools.agentMcpServers` is not offered: Claude Code's file with MCP servers can also hold a key.

## Tests

`tests/calls.rs` makes every call again that `tests/record` made with the TypeScript server, over
HTTP on a real database and repository, and compares answers and commands; then once more with every
named request sent twice. `tests/catalog.rs` holds the texts to the originals and to a size.
`tests/work.rs` covers secrets and the queue, which the recordings could not reach.
`tests/sessions.rs` checks what a program is told to connect to and the bridge, and has a client of
the official SDK, by hand:

    VANISH_MCP_SDK=<folder of @modelcontextprotocol/sdk> cargo test -p vanish-mcp --test sessions -- --ignored
