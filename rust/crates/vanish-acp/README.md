# vanish-acp

The Agent Client Protocol client that drives Google's own, unmodified `agy acp`, the only ACP
agent Vanish keeps. Nothing here reads a vendor's token files or calls a vendor's servers.

## What it does

- `launch` with a `Home`: `Home::Profile` is one folder per account, handed to `agy`; the user
  picks one. The crate creates the folder, writes the sign-in choice to `agy`'s `settings.json`
  and reads nothing. `Home::Shared` is the folder of the user's own `agy` (accounts and chats
  taken over from Orca): `agy` uses the sign-in it has there, and nothing is written or read.
  Both pass `--gemini-dir` and `--app-data-dir`; a chat resumes only with the pair it is in.
- `Agent`: the program with an open (new, resumed or copied) session, for a caller that runs the
  turns: requests go out in order, and answers and the agent's own messages arrive in one stream.
  `Agent::connect` talks to an agent in this process instead.
- `SignIn`: a Google account, a Gemini API key, or Agent Platform (key and/or project). A key
  reaches `agy` only through its environment; it is not logged, printed or written.
- `Login`, `logout`: `agy acp --login` (link out, code in) and the ACP `logout` request.
- `SessionInfo`: models, options, modes and commands as the session reports them, and nothing else.
- What an agent's messages mean: `ToolState` (one tool call from its updates, cut to size),
  `UpdateSteps` (its checklist), `Form`, `question` and `approval_options` (what it asks),
  `RuntimePolicy` with `permission_disposition` (what needs no question), `read_text_file`
  (confined to the session's folders), `display_text`. The bridge in `vanish-core`
  (`sessions/acp`) turns them into turns and items.
- `prompt_blocks`: text and attachments as ACP content blocks.
- `configured_mcp_servers`: the MCP servers a profile's `mcp_config.json` makes `agy` start by
  itself, so that nobody starts them twice. Servers of its plugins are not looked up.

## What needs which `agy`

Only documented interfaces are used. Older releases lack them:

| From | What |
| --- | --- |
| 1.5.0 | `agy acp` as documented, with a second prompt steering the running turn |
| 1.5.10 | replies after a turn ended arrive as ordinary updates |
| 1.5.23 | `session/fork`, announced as `sessionCapabilities.fork` (`SessionInfo::can_fork`) |
| 1.5.30 | one sign-in per profile; older releases share one for all |

## Not ported

- Install and download of `agy`; the caller passes the executable's path.
- Gemini Enterprise as its own sign-in choice, and the fake `SSH_CONNECTION` and `BROWSER`
  helper (`agy` may open a browser on the server).
- ACP `authenticate` for a Google account: a signed-out `agy` surfaces as
  `Error::AuthRequired`.
- Anything read from `agy`'s logs, databases or local server: allowance, the work of
  running subagents, MCP readiness, where in a file an edit is. Why a turn failed is told as far
  as `agy` says it over ACP (`vanish-core`'s `sessions/acp/failure.rs`).
- Client terminals and file writes: `agy` is told there are none.

## Replaces

`apps/server/src/provider/acp/Antigravity{AcpSupport,ClientFiles,Protocol}.ts`,
the login and URL checks of
`Drivers/AntigravityDriver.ts` and `antigravityAuthSupport.ts`, and the parts of
`packages/provider-acp` and `packages/effect-acp` those use.

## Tests

- `src/parity.rs`: `tests/fixtures/expected.json` is the TypeScript code's answer for each
  case in `cases.json`; `generate.ts` says how to write it again.
- `tests/replay.rs`: the test binary plays the agent. `acp_*.ndjson` are recorded transcripts
  from `apps/server/testkit/fixtures`. No recording of `agy` exists, so `antigravity_*.ndjson`
  are derived from the TypeScript tests' frames.
- Turns are tested in `vanish-core` (`tests/acp_replay.rs`).
