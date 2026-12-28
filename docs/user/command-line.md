# Command line

The program `vanish` runs the server, and lets scripts work with chats, projects and workflows. It comes with the app, in the folder `server` next to the app's program. On Linux that is `~/.local/opt/Vanish/server/linux-x64` or `linux-arm64`, also on a server without the app. `vanish --help` lists all commands, and `vanish COMMAND --help` shows the options of one.

## Commands

These talk to the server that runs on this computer. They need no sign-in.

| Command | What it does |
| --- | --- |
| `vanish FOLDER` or `vanish app [FOLDER]` | Opens a folder in the app. |
| `vanish thread` | Lists, starts and reads chats, and sends messages: `list`, `start`, `send`, `show`, `configure`. |
| `vanish project` | Lists and changes projects: `list`, `add`, `rename`, `remove`. |
| `vanish workflow` | Starts and steers runs of [workflows](workflows.md): `start`, `list`, `show`, `resume`, `cancel`, `signal`, `questions`, `withdraw`, `hooks`. |
| `vanish usage` | Prints `tokens`, `cost` or `limits` as JSON. It shows what the server knows and asks no vendor. |
| `vanish environment name [NAME]` | Shows or changes the name this computer has on your devices. `--reset` takes the computer's own name again. |
| `vanish browser open URL` | Opens a page in the browser of the chat it is called from, or else in this computer's browser. |
| `vanish doctor` | Shows the size of the database and checks the settings file. `--fix` gives free space back to the disk. |
| `vanish service` | Starts the server with this computer, see [below](#start-with-the-computer). |
| `vanish stop` | Ends the running server in order. |

Without a server running, use these:

| Command | What it does |
| --- | --- |
| `vanish serve` | Runs the server until you stop it with `Ctrl+C`. |
| `vanish browser setup` | Lets a Linux computer run the [built-in browser](browser.md): it adds missing libraries, fonts and a permission. It needs `sudo` and prints the exact command. |
| `vanish --version` | Prints the version. |

## Chats from a script

```sh
id=$(vanish thread start . "Find why the tests are slow")
vanish thread send "$id" "Now fix it" --wait
vanish thread send "$id" "Start over: review the changes" --fresh
vanish thread show "$id"
vanish thread list
```

- `--wait` prints the reply. The exit code is `1` when the run failed or was stopped, and `2` when it waits for an answer. The next `vanish thread send` answers it.
- `--json` prints JSON and nothing else.
- `-` instead of the message reads it from standard input.
- `--worktree BASE` starts the chat in a new worktree from that branch, tag or commit.
- `--provider` and `--model` go together. `--option ID=VALUE` sets an option of the model, such as `effort=high` for Claude or `reasoningEffort=high` for Codex. `vanish thread configure` shows or changes them later.
- `--fresh` starts a new session without what was said before. `/clear` is sent as ordinary text here.

## Start with the computer

The server normally starts with the app and ends when you quit. Phones, scheduled tasks and workflows need it all the time. Switch on **Start the server with its computer** in **Settings → Maintenance**, or run:

```sh
vanish service install
```

From then on the server starts when you sign in to Windows, or with the computer on Linux, and comes back after a crash. Quitting the app no longer ends it, and an older version there gets the new one [with a press on another computer](installing.md#updates). You need no administrator rights. Linux needs systemd; if your account's programs may not run while you are signed out, the command says what an administrator has to run once.

- `vanish service status` shows whether it is on and whether a server runs.
- `vanish service restart` ends the server and starts it again. It refuses while agents work, unless you add `--force`.
- `vanish service remove` switches it off. A running server goes on until you quit the app; `--stop` ends it at once. Your data stays.

On Windows the server does not run before you sign in, because the agents need your files and sign-ins.

## Options of `serve`

| Option | Meaning |
| --- | --- |
| `--base-dir FOLDER` | The data folder. |
| `--port PORT` | The port, 8264 if you do not say. `0` takes any free one. |
| `--socket PATH` | Listens on this socket file and on no port. Linux only. |
| `--stop-with-parent` | Also stops when its standard input closes. |

All other commands that need a server take `--base-dir` too.

The server listens on this computer (`127.0.0.1`) and on its Tailscale address, and nowhere else. One data folder has one server at a time.

## The data folder

Everything Vanish keeps is in `.vanish` in your home folder:

| Folder or file | What is in it |
| --- | --- |
| `userdata` | The database with your chats, `settings.json`, `keybindings.json`, attachments and logs. |
| `worktrees` | The worktrees of your chats, unless you chose another place. |
| `workflows` | Your [workflow files](workflows.md). |
| `caches` | Can be made again. |

To save a copy of your data, stop the server first. The folder `userdata` also holds your saved secrets, so keep the copy private.

## Environment variables

| Variable | Meaning |
| --- | --- |
| `VANISH_HOME` | Another data folder, as a full path. The app and the server both read it. |
| `VANISH_TERMINAL_SHELL` | The program that new terminals start, as a path. |
| `VANISH_ENVIRONMENT_LABEL` | The name of this server, instead of the computer's name. |
| `VANISH_LOG` | How much the server writes in its log, such as `debug`. |
| `VANISH_LOG_DIR` | Another folder for the log of the app. |

Set them for your user account, quit Vanish so that its server ends too, and start it again.
