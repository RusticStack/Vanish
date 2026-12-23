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
- `Session`: new or resumed session, prompts, cancel, approvals, questions, model and mode,
  confined `fs/read_text_file`, and a bounded stream of provider-neutral `event::Event`s.
  Models and usage are only what ACP reports. `clientInfo` is `vanish`.
- `prompt_blocks`: text and attachments as ACP content blocks.

## What needs which `agy`

Only documented interfaces are used. Older releases lack them:

| From | What |
| --- | --- |
| 1.5.0 | `agy acp` as documented, with a second prompt steering the running turn |
| 1.5.10 | replies after a turn ended arrive as ordinary updates |
| 1.5.23 | `session/fork`, announced as `sessionCapabilities.fork` (`SessionInfo::can_fork`) |
| 1.5.30 | one sign-in per profile; older releases share one for all |

## Not ported

What a user notices:

- Usage limits: no Antigravity allowance or reset time is shown.
- Subagents: their work cannot be followed; no subagent cards or transcripts.
- Late replies: text `agy` sends after a turn ended still arrives, but starts no new turn and is
  not attached to the finished one.

Also not ported:

- Install and download of `agy`; the caller passes the executable's path.
- Gemini Enterprise as its own sign-in choice, and the fake `SSH_CONNECTION` and `BROWSER`
  helper (`agy` may open a browser on the server).
- ACP `authenticate` for a Google account: a signed-out `agy` surfaces as
  `Error::AuthRequired`.
- Anything read from `agy`'s logs, databases or local server: turn outcome diagnosis, MCP
  readiness, edit hunk placement, workspace check on resume.
- Client terminals and file writes (`agy` is told there are none), prompt steering, read repair
  of subagent reads beyond completing a served `client_view_file`.
- Orchestration: starting a fresh session when resume fails, restarting after a stop.

Events that arrive between turns are passed on. A failed turn fails every open tool call.

## Replaces

`apps/server/src/provider/acp/Antigravity{AcpSupport,ClientFiles,Protocol}.ts`,
`orchestration-v2/Adapters/AntigravityAdapter.ts` (provider side), the login and URL checks of
`Drivers/AntigravityDriver.ts` and `antigravityAuthSupport.ts`, and the parts of
`packages/provider-acp` and `packages/effect-acp` those use.

## Tests

- `src/parity.rs`: `tests/fixtures/expected.json` is the TypeScript code's answer for each
  case in `cases.json`; `generate.ts` says how to write it again.
- `tests/replay.rs`: the test binary plays the agent. `acp_*.ndjson` are recorded transcripts
  from `apps/server/testkit/fixtures`. No recording of `agy` exists, so `antigravity_*.ndjson`
  are derived from the TypeScript tests' frames, and their expected events are written by hand.

`event.rs` and `patch.rs` are copies of `vanish-codex`'s and belong in a shared crate.
