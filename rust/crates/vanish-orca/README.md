# vanish-orca

Moving over from Orca ADE ("Moving over from Orca" in DECISIONS.md). A new feature, not a port.
Read only: nothing of Orca's or a vendor's is written, and no login file is opened.

- `scan(ScanOptions)`: accounts, SSH servers, projects with worktrees, chats, what was left out and why.
- `apply(&Scan, &Choices, &impl Host)`: each item is looked up (`Host::find`) before it is added, so a
  repeated or interrupted import only adds what is missing. Returns a per-item report.
- `read_history(provider, path)`: the last 200 messages (first request kept), bounded.
- `clean_environment`: what a vendor program should be started with.

## Continuing a chat

| Program | How | Must be equal |
| --- | --- | --- |
| Claude Code | Agent SDK `resume` (copy: `forkSession`) | `cwd`; the config folder holding the session. Account folders link `projects` to `~/.claude`, so any account can resume. For the default account leave `CLAUDE_CONFIG_DIR` unset. |
| Codex | app-server `thread/resume` (copy: `thread/fork`) | the `CODEX_HOME` holding the rollout. |
| Antigravity | ACP `session/resume` (else `session/load`) on `agy acp --gemini-dir … --app-data-dir …` | that pair of folders; no fork exists. Not verified against `agy`. |

Shown but not continued: the folder is gone or unknown, a thread only in Orca's own Codex home,
Antigravity app conversations. A chat another program has open is skipped unless a copy is chosen.

Vanish must not depend on what Orca adds: `ORCA_*` and the account variables inside Orca terminals,
hooks and wrappers under `~/.orca`, the `orca` shim on `PATH`, and Orca's copying of `settings.json`
between account folders (settings can drift apart after the move).

## The core provides (`Host`)

`find`, `add_account`, `add_server`, `add_project`, `add_chat` (chat and history in one step), and
settings to hold the accounts' folders and the choices. Vendor programs are started with the chat's
`cwd`, its folder from `Continuation`, and `NewChat::fork`.

## Check after Orca updates (tested: 1.4.320)

- `orca account|repo|worktree|environment list --json`: field names.
- `orca-profile-index.json`, `profile-state.db` (`repos`, `settings`, `sshTargets`, `worktreeMeta` and
  its parts tables), `agent-session-domain.db`.
- `claude-profiles/<id>/home`, `codex-runtime-home/home`, `agy-sessions`.
- Vendor side: Claude `sessions/<pid>.json`, Codex `thread-writer-locks`, `session_index.jsonl`,
  `history_base`, Antigravity `conversation_summaries.db` and transcripts.

## Missing

WSL accounts; projects and chats that live on an SSH or remote Orca server; OpenCode and other
agents; titles Orca itself gave a chat; reasoning and tool calls in history; Antigravity
transcripts split into chunks; removing `[Orca: …]` context from prompts. Linux is not tested
(Orca's program there is `orca-ide`; its data folder is assumed to be `~/.config/orca`).

## TypeScript

Replaces none. The Claude and Codex record and title rules follow
`apps/server/src/project/AgentSessionScanner.ts` (`tests/fixtures/generate.mjs` produces the
expected results from it). `examples/counts.rs` prints numbers for this PC.
