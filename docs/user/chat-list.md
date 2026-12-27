# Chat list

The list on the left holds the chats of all your projects and computers. `Ctrl+B` hides and shows it.

## Projects, workspaces and agents

The list has three levels:

- **Project.** A press folds it. Folded, it still shows how many chats it has and the state that needs you most. **+** starts a chat in a new worktree, or in the folder itself when the project has no Git.
- **Workspace.** A folder in which agents work: the project's own, marked **primary**, and each worktree that has chats. It shows one state for all of them, the branch, the pull request, the computer when it is another one, and the time of the last activity. A press opens the chat you looked at last, **+** starts another one in the same folder. The menu also opens the folder in your editor, settles or archives all its chats, and deletes the worktree.
- **Agent.** One line for each chat. From three on, a line such as **3 agents** folds them. A chat that needs you never hides behind it.

Chats that an agent started stand below the one that started them. When they work in worktrees of their own, these stand below its workspace, and a line such as **2 children** folds them.

The buttons beside **Projects** fold all projects and add one. Chats without a project are under **No project**. What you fold stays folded, also after a restart.

For one list of all chats, turn off **Projects as folders** in the filter above the list, in **Settings → General** or in the command palette.

## Order and groups

Snoozed and settled chats are in their own sections at the bottom. A workspace leaves the list when all its chats are there, and comes back with the first of them.

- Drag a project or a workspace to change its place. **Move up** and **Move down** in its menu do the same.
- `Ctrl+Shift+P` pins the open chat: it moves to the top of its project.
- Drag a chat to pin or settle it, or to change its place among the pinned ones.
- Drop files on a chat to attach them to its next message. Drop folders on the list to add them as projects.
- The filter above the list shows only some projects, or only some of your computers.
- To collect chats in named groups, use **Add to group** in a chat's menu. **Settings → Threads → Thread groups** turns groups off.

In the list without projects, the sections are **Pinned**, **Active**, **Snoozed** and **Settled**. With **Settings → General → Working section** on, chats whose agent is busy get a section of their own.

A chat that waits for you shows the first words of its question, or of the command it wants to run.

To change several chats at once, click them with `Ctrl` or `Shift` held and right-click one of them.

## Put chats away

| Action | What happens |
| --- | --- |
| **Snooze** | The chat sleeps until the time you pick, then comes back marked **Woke**. **Until the PR changes** is there for a chat with an open pull request. |
| **Settle** (`Ctrl+Shift+S`) | The chat counts as done and moves to **Settled**. |
| **Archive** | The chat leaves the list. Find it in **Settings → Archive**, where **Unarchive** brings it back. Its side chats and the chats of its subagents go and come back with it. You cannot archive a chat while its agent works. |
| **Delete…** | The chat is gone for good. If only this chat uses its worktree, Vanish asks whether to delete that too. |

For 5 seconds you can take back a settle, a snooze, an unpin, an archive or a discarded draft, also of a whole group: use the notice or `Ctrl+Z`.

A chat that sleeps **until the PR changes** comes back after a review, a comment by somebody else, the result of the checks, a conflict, a merge or a close, and says which. Its agent is not told and does not start. This can take up to 15 minutes while Vanish is not open anywhere.

While a chat is settled or archived, its agent does not [watch pull requests](files-and-git.md); the notice says so. It watches again when the chat comes back, and hears what happened meanwhile.

Chats can also settle by themselves. **Settings → Threads** has **Auto-settle merged threads** and **Auto-settle inactive threads**. A merge leaves a chat whose last turn failed where it is. New activity brings an inactive one back. The times that the snooze menu offers are in **Snooze options** on the same page.

## Find a chat

Search looks at titles and at what was written. A result from a message opens the chat at that message. `Ctrl+1` to `Ctrl+9` open the first nine chats of the list; hold `Ctrl` to see the numbers.

Messages you started and did not send stay in the list as drafts, in the workspace they are for, until you discard them. A project can have several.

To jump between the chats you had open last, give **Thread: Recent: Next** a shortcut with `Ctrl` in **Settings → Keybindings**. While you hold `Ctrl`, a list shows where letting go leads.

## What needs you

The list says what each chat is doing: **Working**, **Approval** and **Input** when the agent waits for you, **Needs you** when it stopped at something that only you can do or allow, **Limited** at a usage limit, **Failed**, or **Done** when there is an answer you have not read. **Mark unread** in the menu sets it back to unread.

For messages from the system or a sound, set **Settings → General → Thread notifications**. **Only when a thread needs you** leaves out the chats that just finished.

## Links

**Copy link** in the menu gives an address that opens the chat in Vanish on this computer.
