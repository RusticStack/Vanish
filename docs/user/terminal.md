# Terminal

`Ctrl+J` opens a terminal below the chat, in the folder the chat works in. You can also open terminals in the panel on the right.

| Keys, while a terminal has the focus | |
| --- | --- |
| `Ctrl+N` | New terminal |
| `Ctrl+D` | Split to the right |
| `Ctrl+Shift+D` | Split downwards |
| `Ctrl+Alt+[` and `Ctrl+Alt+]` | Previous and next terminal |
| `Ctrl+W` | Close |

Closing a terminal stops what runs in it. To give the agent something from a terminal, select it, right-click and choose **Add to chat**. A command in an answer can be run with **Run in terminal**.

On Windows, Vanish uses PowerShell 7 when it is installed, otherwise Windows PowerShell. On Linux it uses the shell in your `SHELL` variable. To use another program, set the environment variable `VANISH_TERMINAL_SHELL` to its path. See [Command line](command-line.md).

## Project actions

An action is a command you run often in a project, such as starting the dev server or the tests. Add one with **Add project script** in the chat's panel, or in **Settings → Projects** under **Actions**. Run it from the chat's panel or the command palette, or give it a [shortcut](keyboard.md).

An action can also run without you:

- **Run by itself when a worktree is created** is for things like installing packages. With **Wait for it to finish before the agent starts**, the agent begins only after it.
- **Run in the thread's worktree when the thread settles** is for cleaning up.

Only one action of a project can do each of these. For a dev server there are **Stop this action when the thread settles** and, with a preview address, **Open the preview when this action runs**.

**Default actions** apply to every project that has no list of its own. A project can also bring actions in its [project file](project-file.md).

Actions get two environment variables: `VANISH_PROJECT_ROOT` is the project's folder, and `VANISH_WORKTREE_PATH` is the chat's worktree when it has one.

## Dev servers

When a terminal of the chat starts a server, **Servers** in the chat's panel lists it, such as `localhost:5173`. Click it to open the page in the [built-in browser](browser.md), or right-click it for **Open in browser** and **Stop**. This also works for a server on [another computer](other-computers.md): **Open in browser** then makes its port reachable on this computer for as long as you stay in the chat. On Windows, servers that the agent started itself are not listed.
