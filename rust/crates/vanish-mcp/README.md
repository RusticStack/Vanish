# vanish-mcp

Vanish gives Claude Code, Codex, Antigravity, Devin and Grok Build access to its tools through
one MCP server at `POST /mcp`.

## Use

- Make one `Mcp` from `Services` and give every request to `/mcp` to `Mcp::handle`. The door in
  front of it must check the header `x-vanish-app` and refuse a browser's `Origin`.
- Implement `host::Host`: what the tools need besides the other crates.
- Make one `sessions::ChatSessions` before the provider accounts, give it to their bridges, and
  `connect` it once the `Mcp` exists; until then sessions wait. `report_to` tells which of the
  user's servers did not start.
- A server that listens on a Unix socket only (a computer reached over SSH) answers `Host::bridge`;
  its programs then start `vanish mcp-bridge`, which is `bridge::run`.
- The methods of `Mcp` in `gateway/methods.rs` and `agent_mcp_servers` answer `mcpGateway.*`,
  `provider.mcpSignIn.*` and `tools.agentMcpServers`.
- Requests below `/mcp/up/` (`RELAY`) also go to `Mcp::handle`.
- Keep the logs of `rmcp` and `oauth2` at `info` or above: below it they print codes and addresses.
- A program Vanish did not start may use `/mcp` too, for example
  `claude mcp add --transport http vanish http://127.0.0.1:<port>/mcp --header "x-vanish-app: 1"`.

## How it works

- `src/tools.json` holds the names, texts and argument schemas, one tool per line. Models were
  evaluated with these texts, so change one only on purpose: `tests/catalog.rs` holds them to the
  recorded ones.
- Nothing is kept per session. A bearer token, signed with a key of this server run, says which chat
  and which account a call comes from.
- An agent may do what its chat may: with full access everything the user may, else nothing in a
  chat with more rights than its own.
- A request without a token comes from such a program outside. It has the user's rights and no chat
  of its own: tools about "this chat" are not listed for it (`"when": "chat"`) and say why when they
  are called. A wrong or ended token is refused.
- A command's id is made from the caller and its `clientRequestId`, so a repeated call does nothing
  a second time. A change goes on when the caller stops waiting.
- `environmentId` sends a call to another computer of the user (`elsewhere`, `Host::others`). It
  runs there for a `Visitor`, who has no chat there and at most the modes of the one that asks. A
  call whose answer was lost is asked again only when it reads or has a `clientRequestId`.
- An answer that takes longer than five seconds becomes an event stream with signs of life, because
  programs give up on a silent connection.
- Claude Code and Codex search the full list themselves. Codex gets `delegate_task` and
  `vanish_thread_wait` directly by a second registration (`x-vanish-direct-tools: 1`). The ACP
  clients for Antigravity, Devin and Grok Build list five tools and reach the rest through
  `tool_search` and `tool_call` (`x-vanish-tool-exposure: deferred-proxy`). This keeps agents
  such as Antigravity from putting every tool description into each prompt.
- The bridge passes each message on stdin to the socket and each answer to stdout. It keeps no
  state, reads the chat's token from its environment, where other users cannot see it, and ends
  with its input; calls that still wait are cancelled then.

## The user's own MCP servers

`user_tools` hands the servers of the settings to all three programs. A server that wants a sign-in
is one of two kinds:

- The program signs in itself and keeps the token. Vanish asks it for the page, shows the page to
  the user and gives the address the browser came back to to the program.
- With `mcpGatewayEnabled`, Vanish signs in once for all chats (`gateway/`). The programs then get
  `/mcp/up/<name>` instead of the server; the relay adds the token and passes requests on as they
  are. The programs never see the token. It is kept in the server's store of secrets.

A token goes only to the address it was made for: HTTPS or this computer, no redirect is followed,
and a secret of the settings goes only to the server's own origin or an address the user named.
The relay reads the settings for each request, so a change or a sign-out counts at once. Nothing is
renewed in the background: the first request after the end of a token renews it.

## A review by other models

`vanish_review` answers with `skills/vanish-review/SKILL.md`: how to give a change to models of other
vendors with `delegate_task` and prove what they claim. Only the user starts one. Subagents are not
offered it, so a reviewer starts no reviewers.

## Pages in the chat

`html_render` stores a page with its local images in it, and pictures of it for a wide and a narrow
row (`page/`, `tools/pages.rs`). The row shows the picture; a click opens the stored page in the
browser of the app. A still picture needs no web view in the chat and costs nothing while it is
shown. `agy` reports only a summary of a call, so its bridge asks for the result (`kept.rs`).

## Missing

- Signing in to the user's MCP servers for agents where the server has no address (the bridge).
- Starting servers that are programs only when they are used.

## Decisions

- There are no tools for issues, for pull requests other than linking and watching (agents use
  `gh` or `gt`), review guides, themes, widgets, broadcast, voice and a store for workflows, and no outside
  clients with sign-in.
- Tools are named `vanish_*`. Output schemas are not listed: they would be two thirds of the list.
- `vanish_thread_search` finds a chat by whole words and parts of them, without the app's typo
  matching and without weighing how often a chat is used.
- No protocol session: a call without `MCP-Session-Id` is answered.
- `tools.agentMcpServers` reads Codex's and Antigravity's configuration only: Claude Code's file
  with MCP servers also holds its account and can hold a key.
- A sign-in page on another origin than its issuer is refused unless the server names itself in its
  answers (RFC 9207) or the settings name the issuer.
- The icon of a server is the `favicon.ico` of its own origin.

## Tests

`tests/calls.rs` makes every recorded call (`tests/fixtures/calls`) again, over HTTP on a real
database and repository, and compares answers and commands; then once more with every named request
sent twice. `tests/catalog.rs` holds the texts to the recorded ones and to a size.
`tests/work.rs` covers secrets and the queue, which the recordings could not reach.
`tests/outside.rs` is a program without a token. `tests/gateway.rs` signs in to an invented server
with an invented sign-in page, both on 127.0.0.1.
`tests/sessions.rs` checks what a program is told to connect to and the bridge, and has a client of
the official SDK, by hand:

    VANISH_MCP_SDK=<folder of @modelcontextprotocol/sdk> cargo test -p vanish-mcp --test sessions -- --ignored
