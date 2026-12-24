# Project file

A project can bring its own settings in a file named `vanish.json` in its folder. Put it under version control, and it works the same on every computer. You do not need one.

```jsonc
{
  "iconPath": "assets/logo.svg",
  "worktreeSubmodules": "top-level",
  "ignoreRepositories": ["vendor/big"],
  "scripts": [
    {
      "name": "Install",
      "command": "npm install",
      "icon": "configure",
      "runOnWorktreeCreate": true,
      "async": false
    },
    {
      "name": "Dev server",
      "command": "npm run dev",
      "icon": "play",
      "previewUrl": "http://localhost:5173"
    }
  ]
}
```

Comments and commas after the last item are allowed. If one part of the file is wrong, Vanish uses nothing of it, and the project's page in **Settings → Projects** says that the file cannot be read.

## Fields

| Field | Meaning |
| --- | --- |
| `iconPath` | The picture of the project, as a path inside it. |
| `defaultThreadEnvMode` | With `worktree`, new chats start in a new worktree, with `local` in the project's folder. A choice in the settings wins. |
| `worktreeSubmodules` | Which Git submodules a new worktree gets: `recursive` (all, also nested ones), `top-level` or `none`. If you set **Submodules** in **Settings → Worktrees**, that wins. |
| `worktreeSparsePatternsPath` | The path of a file with Git sparse-checkout patterns. New worktrees then hold only the matching files. The file must exist on the branch that is checked out. |
| `ignoreRepositories` | In a project with several repositories: the paths Vanish leaves out. |
| `scripts` | Up to 50 actions, see below. |
| `worktreeLayout` | Your own commands that make and remove worktrees, see below. |

## Scripts

Nothing in this list runs by itself just because it is there. Take the ones you want with **Settings → Projects → (your project) → Take from the project's file**. They are then [actions](terminal.md) of the project, which you can change.

| Field | Meaning |
| --- | --- |
| `name` | How the action is called. Required. |
| `command` | What runs in the terminal. Required. |
| `icon` | `play`, `test`, `lint`, `configure`, `build` or `debug`. |
| `runOnWorktreeCreate` | Runs when a new worktree is made. |
| `async` | With `runOnWorktreeCreate`: `false` makes the agent wait until it is done. |
| `runOnSettle` | Runs in the chat's worktree when the chat settles. |
| `stopOnSettle` | Stops the action when the chat settles. |
| `previewUrl` | An address the browser offers in a new tab. |
| `autoOpenPreview` | Opens that address when the action runs. |

A command finds the project's folder in the variable `VANISH_PROJECT_ROOT` and the chat's worktree in `VANISH_WORKTREE_PATH`.

## Your own worktree commands

Use `worktreeLayout` when `git worktree add` alone is not enough, for example because the build needs a folder beside the checkout.

```json
{
  "worktreeLayout": {
    "create": "./scripts/new-worktree.sh",
    "remove": "./scripts/remove-worktree.sh"
  }
}
```

`create` is required, `remove` is not. They run in the project's folder, with `cmd` on Windows and `sh` on Linux (the example is for Linux), and may take 10 minutes.

These commands run with your rights, outside of any limits of the agent. Vanish asks you before it runs them, and asks again whenever their text changes. You can take an approval back under **Worktree commands** on the project's settings page.

| Variable | Value |
| --- | --- |
| `VANISH_PROJECT_ROOT` | The project's folder. |
| `VANISH_WORKTREE_ROOT` | The folder to fill for this chat. |
| `VANISH_WORKTREE_PROJECT_PATH` | Where the project's copy belongs in it. |
| `VANISH_WORKTREE_BRANCH` | The chat's branch. |
| `VANISH_WORKTREE_BASE` | The branch to start from. It can be empty. |
| `VANISH_WORKTREE_REPOSITORIES` | The chosen repositories, one path on each line. |

`create` must make each checkout with `git worktree add`, on the chat's branch. It also runs again when the folder has to be restored, so it must cope with a branch that exists already.
