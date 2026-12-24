# Command line

The app starts its server by itself. You need the program `vanish` only to run the server without the app, for example on a computer that should always be reachable, or to set up the browser on Linux. It comes with the app, in the folder `server` next to the app's program.

## Commands

| Command | What it does |
| --- | --- |
| `vanish serve` | Runs the server until you stop it with `Ctrl+C`. |
| `vanish service install` | Linux: keeps the server of your account running in the background, also after a restart of the computer. Takes `--base-dir` and `--port`. |
| `vanish service status` | Linux: shows whether it runs. |
| `vanish service remove` | Linux: stops it and no longer starts it. |
| `vanish browser setup` | Lets a Linux computer run the [built-in browser](browser.md): it adds missing libraries, fonts and a permission. It needs `sudo` and prints the exact command. |
| `vanish --version` | Prints the version. Also `-V`. |
| `vanish --help` | Prints the help. Also `-h`. |

### Options of `serve`

| Option | Meaning |
| --- | --- |
| `--base-dir FOLDER` | The data folder. |
| `--port PORT` | The port, 8264 if you do not say. `0` takes any free one. |
| `--socket PATH` | Listens on this socket file and on no port. Linux only. |
| `--stop-with-parent` | Also stops when its standard input closes. |

`vanish browser setup` takes `--base-dir` too, for a server with another data folder.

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
