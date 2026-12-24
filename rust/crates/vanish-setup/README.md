# vanish-setup

Project scripts that run in a terminal when a worktree is made or a chat settles, and the progress
of a worktree's setup as clients see it. Built on `vanish-terminal`.

## Covers

- **Which script runs** (`resolve_scripts`, `setup_script`, `settle_script`) and its variables
  `VANISH_PROJECT_ROOT` and `VANISH_WORKTREE_PATH`.
- **Running it** (`SetupScripts`): opens a terminal, waits until the shell reads commands, asks
  whether the command is still allowed, types it, and reports the exit code and the lines it
  prints. A script that ends with 0 has its terminal closed. A thread started from outside with
  less than full access runs nothing.
- **Shells**: PowerShell, Bash, zsh and other POSIX shells, fish, Nushell. cmd.exe cannot report the
  end of a script and is refused when the end is wanted.
- **Progress** (`WorktreeSetups`): the stages of a setup, a stream for `subscribeWorktreeSetup`,
  cancelling, and who holds a worktree while it is prepared.
- **Running settle scripts** (`SettleRuns`): which worktrees clean-up must keep.

The exit code comes from a line with a random token that the wrapper prints after the script. The
script is parsed at run time, so a syntax error or an `exit` cannot skip that line.

## Missing

- The queue of settle scripts that survives a restart: rows of the database, so `vanish-core`.
- Who may run project commands, and when a launch or a settlement runs them: the caller.

## Traps

- `vanish-terminal` must read the variable `VANISH_TERMINAL_SHELL`. Empty, it gives scripts the
  default shell in place of the one the user prefers for terminals.
- PowerShell without PSReadLine (a screen reader is on, or the module is missing) waits for an empty
  line after a command of several lines. On Windows the wrapped script therefore travels in
  variables (`VANISH_SETUP_SCRIPT_0`, …) that it removes first, and one short line is typed.
- A `LineSink` runs under the terminal manager's lock: it must not block or call the manager.
- Git Bash on Windows needs up to 0.2 s for each typed character while builds use every core: about
  ten minutes for a script of 1,500 characters. The server never picks it for these scripts on
  Windows; only the tests run it.
- fish and Nushell are not installed on the PC this was written on; their wrappers never ran.

## Replaces

`project/ProjectSetupScriptRunner.ts`, `project/WorktreeSetupTracker.ts`, the in-memory part of
`orchestration-v2/PendingSettleScripts.ts`, and the server's use of `shared/projectScripts.ts`.
