# vanish-orca

Moving over from Orca ADE. Read only: nothing of Orca's or a vendor's is written, and no login file
is opened.

- `scan(ScanOptions)`: accounts, SSH servers, projects with worktrees, chats, what was left out and why.
- `scan_programs(ScanOptions)`: the same without Orca, only the chats in `~/.claude` and `~/.codex`.
  Every project comes from a chat; the home folder itself, Downloads, temporary folders and the
  given `scratch` ones are none. Other folders these programs are set to use are not read.
- `known(&Scan, &impl Host)`: which of these Vanish has, and which the user removed there.
- `apply(&Scan, &OrcaChoices, &impl Host, done)`: each item is looked up before it is added, so a
  repeated or interrupted import only adds what is missing. An imported chat is brought up to date
  when its transcript is newer and it has not run in Vanish. What the user removed in Vanish stays
  out until it is chosen by name. `done` gets a report per item; dropping the future stops the
  import after a whole step. SSH servers are not touched: the desktop app keeps them itself.
- `read_history(provider, path)`: the last 200 messages (first request kept), bounded, with the last
  model and reasoning level as the transcript names them; `History::choice` finds them among the
  models of the chat's own account. Orca's own notes are removed from prompts where clearly marked.
- `OrcaScan::from(&Scan)`: what the import screen gets (`vanish-contracts`).
- `clean_environment`: what a vendor program should be started with.

## Continuing a chat

| Program | How | Must be equal |
| --- | --- | --- |
| Claude Code | Agent SDK `resume` (copy: `forkSession`) | `cwd`; the config folder holding the session. Account folders link `projects` to `~/.claude`, so any account can resume. For the default account leave `CLAUDE_CONFIG_DIR` unset. |
| Codex | app-server `thread/resume` (copy: `thread/fork`) | the `CODEX_HOME` holding the rollout. |
| Antigravity | ACP `session/resume` (else `session/load`) on `agy acp --gemini-dir … --app-data-dir …` | that pair of folders. A copy is `session/fork`: `agy` has it since 1.5.23 and announces it in its `initialize` answer (Vanish needs 1.5.30). |

Chats with missing or unknown folders, threads only in Orca's own Codex home and Antigravity app
conversations can be kept as history. A chat without a usable project goes to the scratch project
only by explicit choice. A chat another program has open is skipped unless a copy is chosen.
The server checks the reviewed item keys against a fresh scan before writing. A repeat import
cannot turn a history into a resumable session or replace an existing session with a history.

Vanish must not depend on what Orca adds: `ORCA_*` and the account variables inside Orca terminals,
hooks and wrappers under `~/.orca`, the `orca` shim on `PATH`, and Orca's copying of `settings.json`
between account folders (settings can drift apart after the move). Accounts in Orca's data folder
(`Account::in_orca_folder`) are used where they are. Orca's uninstaller leaves that folder; removing
an account in Orca, or the folder by hand, takes the sign-in with it.

## The server provides (`Host`)

`find`, `add_account`, `add_project`, `history_project`, `find_chat` and `add_chat` (chat and history in one step).
`vanish-server` implements it in `host/orca.rs`. Vendor programs are started with the chat's `cwd`
and its folder from `Continuation`.

## Check after Orca updates (tested with 1.4.320 and 1.4.329)

- `orca account|repo|worktree|environment list --json`: field names.
- `orca-profile-index.json`, `profile-state.db` (`repos`, `settings`, `sshTargets`, `worktreeMeta` and
  its parts tables), `agent-session-domain.db`.
- `claude-profiles/<id>/home`, `codex-runtime-home/home`, `agy-sessions`.
- Vendor side: Claude `sessions/<pid>.json`, Codex `thread-writer-locks`, `session_index.jsonl`,
  `history_base`, Antigravity `conversation_summaries.db` and transcripts.

## Missing

WSL accounts; projects and chats that live on an SSH or remote Orca server; OpenCode and other
agents; titles without a matching native session in Orca's records; reasoning and tool calls in history; Antigravity
transcripts split into chunks; Orca notes without an end mark. Linux is not tested
(Orca's program there is `orca-ide`; its data folder is assumed to be `~/.config/orca`).

## Tests

`tests/fixtures/transcripts.json` holds invented Claude and Codex transcripts with what must be read
from them. `examples/counts.rs` prints numbers for this PC.
