# vanish-acp

Vanish uses the Agent Client Protocol to drive Antigravity, Devin and Grok Build.
Each vendor's program owns its login and talks to its service.

## Devin and Grok Build

`Cli` selects `devin acp --process-model in-process` or `grok --no-auto-update agent stdio`.
Both speak JSON-RPC on standard input and output. Vanish identifies itself as Vanish.
A sign-in request goes back to the user. It never invokes an ACP authentication method for these
programs. A resumed conversation must keep its native id, and a fork must get a different id.

Devin advertises permissions as session options. The client requests message grouping and
subagent events. It removes the plan exit option that grants bypass from one-time approvals.
Only Devin chats advertise ACP client terminals. Commands with arguments run directly. Devin
sends shell source without arguments, which needs Git Bash on Windows. The terminal keeps at
most the last MiB of output. Interrupting or ending a turn also ends its process trees.
Grok receives `autoMode: false` and `yoloMode: false` at session start and on reconnect.
Its `x.ai/ask_user_question` requests use Vanish’s question cards. Answers go back under the
original question text with custom notes separate from selected labels. A session-wide approval
is offered only for the explicit `allow-edits-session` choice. A Grok completion notification
can settle the prompt before its RPC reply only when both the session and prompt ids match.
Vanish uses the model and reasoning choices each CLI supplies in `configOptions`.

The [Devin ACP guide](https://docs.devin.ai/cli/acp/zed) and
[Grok Build scripting guide](https://docs.grok.com/build/cli/headless-scripting)
describe the programs. Their extension messages can change across releases.

## Antigravity and common ACP support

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

`agy` has to be 1.5.30 or newer (`MINIMUM_VERSION`): older releases share one sign-in between all
profiles.

Google documents `agy acp`, its sign-in, sessions, hooks and MCP servers. It does not document
these, so any release may change them:

- `AGY_CLI_FORCE_FILE_TOKEN_STORAGE` and `AGY_ACP_FORCE_FILE_STORAGE`: `agy` keeps the sign-in of a
  profile in the profile's folder. We never read it.
- `--gemini-dir`, `--app-data-dir` and `GEMINI_HOME`: which folder that is.
- `eagerMcpServers` and `systemPrompt` in the `_meta` of a session.
- What lies in the data folder: `brain` is where the agent may write its own notes, a chat in
  `conversations` shows that a profile is in use, and `vanish-usage` reads the databases there,
  read-only, to count tokens.

## Not here

- Installing `agy` (`vanish-providers` does); the caller passes the executable's path.
- Anything that keeps `agy` from opening a browser on the server during a sign-in on Windows. On
  Linux it gets no display.
- ACP `authenticate` for a Google account: a signed-out `agy` surfaces as
  `Error::AuthRequired`.
- Anything read from `agy`'s logs, databases or local server: allowance, the work of
  running subagents, MCP readiness, where in a file an edit is. Why a turn failed is told as far
  as `agy` says it over ACP (`vanish-core`'s `sessions/acp/failure.rs`).
- Client terminals and file writes: `agy` is told there are none.

## Tests

- `src/parity.rs`: `tests/fixtures/expected.json` is the recorded answer for each case in
  `cases.json`.
- `tests/replay.rs`: the test binary plays the agent. `acp_*.ndjson` are recorded transcripts.
  No recording of `agy` exists, so `antigravity_*.ndjson` are written by hand.
- Turns are tested in `vanish-core` (`tests/acp_replay.rs`).
