# Files and Git

The panel on the right shows files, changes, terminals and pages next to the chat. `Ctrl+Alt+B` opens and closes it, and `Ctrl+T` lists what you can open in it.

## Files

**Files** shows the folder the chat works in. `Ctrl+P` goes to a file by name. `Ctrl+Shift+F` searches in the contents.

You can edit text files and save them. If the file changed on the disk meanwhile, Vanish asks before it replaces anything. Select text and choose **Quote** or **Comment** to put it into your next message.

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

How the messages are written is in **Settings → Source control → Commit messages**.

## Worktrees

A worktree is a second copy of your project on its own branch. A chat with **New worktree** changes only its own copy. **Settings → Worktrees** says how branches are named, where the copies are kept and which ones are deleted by themselves. The branch of a deleted worktree stays. **Keep worktrees with local changes**, under **Advanced**, sets which local files protect a worktree from this.

When you delete the last chat of a worktree, Vanish asks whether the worktree goes too, and lists what exists only there: changes without a commit, commits on no branch, or a repository it could not check. **Cancel** deletes neither the chat nor the worktree.

Files that Git ignores, such as `.env`, are missing in a new worktree. Name the ones it needs in a file `.worktreeinclude` in the root of the repository, and Vanish copies them from your project's folder before any action runs. Claude Code and Codex read the same file. [Project file](project-file.md#ignored-files-for-new-worktrees) has the rules.

A project can also be a folder with several repositories. A new worktree then gets a copy of each repository you choose, all on the chat's branch.

## Pull requests

Vanish works with GitHub through GitHub's own program `gh`. Install it and run `gh auth login` once. **Settings → Source control** says whether it is signed in.

- The chat and the chat list show the state of the chat's pull request. A click opens it on GitHub.
- **Link pull request to thread…** in the command palette adds one yourself. The menu of a linked one has **Watch** and **Unlink from this thread**.
- Ask the agent to open a pull request, or to watch one. While it watches, Vanish wakes the agent when checks fail or pass, or when somebody comments or reviews.
- **New thread from pull request…** in the command palette starts a chat on an existing one. Give its address or number.
