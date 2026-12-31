# Files and Git

The panel on the right shows files, changes, terminals and pages next to the chat. `Ctrl+Alt+B` opens and closes it, and `Ctrl+T` lists what you can open in it.

## Files

**Files** shows the folder the chat works in. `Ctrl+P` goes to a file by name. `Ctrl+Shift+F` searches in the contents.

You can edit text files and save them. If the file changed on the disk meanwhile, Vanish asks before it replaces anything. Select text and choose **Quote** or **Comment** to put it into your next message.

Vanish makes a local copy of unsaved text when you pause and every two seconds while you keep typing. If the app stops unexpectedly, reopen the same file on this device to recover the last copy.

If a save fails, your text stays in the editor, including an edit you undid while the save was in progress. Choose **Try again** once the disk or connection is available. If Vanish reports a conflict, **Save** replaces the disk copy. **Load the file and drop my changes** discards your edits. Copy any text you want to keep before choosing.

Quitting gives open and hidden files a chance to finish saving before the server stops. If any are still unsaved, **Keep copies and quit** lets you recover them by opening the same files on this device. Vanish checks the disk before retrying. If this device cannot keep a copy, leave the app open, make space and choose **Try again**.

Vanish also shows Markdown, tables (CSV, TSV), images, sound, video, notebooks, SQLite databases, archives, fonts and Mermaid diagrams. Notebooks and databases are only for reading, and code in them never runs.

`Ctrl+O` opens the file you look at, or the chat's folder, in your editor.

Right-click a file in the tree, its tab, a link to it or its picture for more. **Copy file**, also in the command palette, copies the file itself, so that you can paste it into a folder, a mail or another chat. It is there for files on the computer you sit at. For files on another computer, use **Save a copy…**.

## Review changes

`Ctrl+D` opens the diff. Choose what it compares:

- **Changes**: everything on the chat's branch. You can pick the branch to compare with.
- **Uncommitted**: what is not committed yet.
- One commit, or, while **Settings → Threads → Save files with each turn** is on, the **Latest turn** or an earlier one.

Select lines and press the plus next to them to write a comment. Your comments go to the agent with the next message. The buttons above the files switch between stacked and side by side, and hide whitespace changes and test files. **Settings → Diffs** sets how a diff opens.

## Commit and push

The Git button in the chat's panel offers the next step: **Commit**, **Commit & push**, **Push** or **Pull**. The arrow next to it has the others. For a commit you choose the files and write a message. Leave the message empty and Vanish writes one.

Before it pushes to the default branch, Vanish asks. **Check out feature branch & continue** makes a branch for the change first.

**Automatically pull** in **Settings → Source control** keeps the default branch up to date while its folder has no changes of its own.

Turning off automatic Git fetch in **Settings → Maintenance → Background activity** also stops automatic pulls. With **Protect this PC** on, Vanish waits to pull when the computer is under sustained pressure, even with Git status open. You can still choose **Pull** yourself.

How the messages are written is in **Settings → Source control → Commit messages**.

## Primary and mirror

On desktop or phone, open **Git remotes and large files** from the Git button's menu or the command palette. On a keyboard, press `Ctrl+Alt+G`. The choices belong to the clone on the computer with the project. Its worktrees share them.

If Gitea copies your changes to GitHub, choose the Gitea remote as **Primary** and the GitHub remote as **Mirror**, even if you cloned from GitHub. Choose **Save remotes**. Both remotes must already exist. Choose **Refresh** to compare the pair you just saved. Vanish leaves the copying to your server.

Vanish pushes to the primary even if your branch tracks the mirror. It also uses the primary for status, identifying the project and finding the branch's pull request. The panel warns when Git would push elsewhere.

The choices live in the clone's Git config as `vanish.primaryRemote` and `vanish.mirrorRemote`. Terminal commands still use Git's own push settings. Check the destination before pushing there. **Reset to Git defaults** clears Vanish's choices.

Vanish compares branch tips when you open the panel, choose **Refresh** or push with the panel open. It does not poll the mirror. **In sync** means the tips match. After a successful push, Vanish allows 90 seconds for the mirror to catch up before warning **Mirror is behind**. Refresh to check again. Gitea admins can also see a summary of the last mirror error when available.

**Could not compare** can mean a remote did not answer or this clone has too little history to tell which side is ahead. The comparison downloads no commits.

**Mirror has commits of its own** means the next sync could erase work. Next to the affected branch, choose **Keep locally**, give the copy a new name and choose **Create local branch**. This saves the mirror commit you saw without switching branches, merging or pushing. If the tip moved, refresh and check again.

## Large files

Git LFS can leave a small pointer in place of a large file. **Git remotes and large files** shows how many are missing and their total size. Install Git LFS on the computer with the checkout and choose **Download large files** to fill them in on the current branch.

Downloads use the primary unless an LFS setting such as `lfs.url` in `.lfsconfig` sends them elsewhere. Check **Download** and **Upload** in the panel. Vanish asks before transferring to a host outside the primary and mirror. Choose **Download once** or **Allow this push** only if you trust that address. Cancel to leave it alone. Each new attempt needs its own approval.

Undoing a turn uses large files already stored on that computer. If an earlier version is missing, restore the object to the local Git LFS cache before retrying. **Download large files** fetches the current branch and may not include older versions. If Vanish says the conversation was already rewound but the files could not be restored, check the working tree and staged changes before continuing.

If a push fails, look for a file name and the reason from Git LFS. Restore a missing local object from a copy that has it, check your sign-in, check the server's size limit or quota, or retry when the server is reachable. Another pre-push hook can also stop a push.

## Worktrees

A worktree is a second copy of your project on its own branch. A chat with **New worktree** changes only its own copy. **Settings → Worktrees** says how branches are named, where the copies are kept and which ones are deleted by themselves. The branch of a deleted worktree stays. **Keep worktrees with local changes**, under **Advanced**, sets which local files protect a worktree from this.

When cleanup needs proof that a pull request merged, it checks the primary. A merge on the mirror alone or a primary that cannot answer leaves the worktree in place. Cleanup also keeps the worktree if it cannot confirm which repository an SSH alias names. For Gitea, open the chat or run cleanup manually so Vanish can check the alias with `gt`.

When you delete the last chat of a worktree, Vanish asks whether the worktree goes too, and lists what exists only there: changes without a commit, commits on no branch, or a repository it could not check. **Cancel** deletes neither the chat nor the worktree.

Files that Git ignores, such as `.env`, are missing in a new worktree. Name the ones it needs in a file `.worktreeinclude` in the root of the repository, and Vanish copies them from your project's folder before any action runs. Claude Code and Codex read the same file. [Project file](project-file.md#ignored-files-for-new-worktrees) has the rules.

A project can also be a folder with several repositories. A new worktree then gets a copy of each repository you choose, all on the chat's branch.

## Pull requests

Install the CLI on the computer with the project. For GitHub, run `gh auth login`. For Gitea, use the official `gt` CLI (tested against the 2.3.0 command format). Run `gt auth login` for each instance you use. **Settings → Source control** shows the accounts on each computer and lets you copy the login command.

For a Gitea pull request such as `https://code.example.org:3443/Team/org/kit/pulls/42`, sign in to `https://code.example.org:3443/Team`. The scheme, port and capitalization of the path must match. Vanish never asks you for a token. If SSH uses a different address, set the instance’s `ssh_host` in `gt`. Vanish only uses a mapping that identifies a single signed-in instance.

- The chat and the chat list show the state of the chat's pull request. Select it to open it on its own site.
- **Link pull request to thread…** in the command palette adds one yourself. The menu of a linked one has **Watch** and **Unlink from this thread**.
- Ask the agent to open a pull request or to watch one. When Vanish recognizes the primary, it tells the agent which CLI and repository to use. While it watches, Vanish wakes the agent when checks fail or pass, or when somebody comments or reviews.
- **New thread from pull request…** in the command palette starts a chat on an existing one. Give its address or number.
