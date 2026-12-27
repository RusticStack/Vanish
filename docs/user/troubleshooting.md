# Troubleshooting

## An agent does not start

1. Open **Settings → Providers** and pick the account. Its status says what is missing.
   - **Off**: turn on its switch in the list.
   - **Not installed**: press **Install**. If you have the program, enter its place under **Program path**.
   - **Not signed in**: press **Sign in**.
   - **Needs attention**: the text next to it says why.
2. Start the vendor's program in a terminal (`claude`, `codex` or `agy`). If it fails there too, the problem is not in Vanish.
3. Look at the server's log, see below.

If the chat says that a limit is reached, see [Usage](usage.md).

## Vanish could not start on this computer

The message has two buttons. **Try again** starts the server once more, and **Open log** shows why it did not work.

## The settings file is damaged

If `settings.json` cannot be read, for example after an edit by hand, Vanish says so, uses careful defaults and saves no setting until it is repaired. **Open file** shows it. A repaired file is used at once.

## A chat is stuck

Press `Esc` or the stop button. If the agent does not react, **Force stop** shows in the chat. To see what still runs, open **Settings → Maintenance → View diagnostics**. The list **Processes** shows the server, its agents and its terminals. You can **Stop** or **Kill** what agents and terminals started.

**No output for 10 min** in a Codex chat means that Codex waits for a command that has printed nothing for that long. Some commands are only slow and quiet; others wait for an answer that nobody can give. The stop button ends the command together with the turn. Claude Code has its own time limit for commands.

## A command of an agent fails instead of asking

Nobody can type into the commands of Claude Code and Codex. Vanish therefore tells Git not to ask for a name or password in the terminal, and programs not to open a pager or an editor. Such a command then ends with an error the agent can read, or goes on. Your own settings win: a value for `GIT_TERMINAL_PROMPT`, `PAGER` or `EDITOR` in the [account's environment variables](accounts.md) or on the computer, and what your Git configuration names.

## The computer is slow

**View diagnostics** also shows how much processor time and memory each process uses, and how that was over the last hour. The numbers are kept until the server restarts.

## The disk is full

Worktrees can take a lot of space. **Settings → Worktrees** has rules that delete old ones, and **Settings → Maintenance** has rules for old logs and files of the browser. **Delete now** applies all these rules at once. **Last run** then shows what was removed, what was kept, and why.

The database gives its free space back to the disk by itself. `vanish doctor` shows its size, and `vanish doctor --fix` does it at once, also while agents work.

## Agents stop when the computer sleeps

Turn on **Keep awake while agents work** in **Settings → Maintenance**. Closing the lid still puts the computer to sleep. **Continue threads after restarts** goes on with chats that a restart or a crash cut off. If that cut a `/compact`, it runs again, and then the messages that waited for it go out.

## Logs

Vanish sends no logs anywhere. The page **Diagnostics** opens both:

- **Server log**: `server.log` in `userdata/logs` of the [data folder](command-line.md).
- **App log**: `vanish.log`. On Windows it is in `%LOCALAPPDATA%\dev.rusticstack.vanish\logs`, on Linux in `~/.local/state/dev.rusticstack.vanish`.

**Versions** on the same page copies the version numbers for a report.

For a computer that does not connect, see [Other computers](other-computers.md).
