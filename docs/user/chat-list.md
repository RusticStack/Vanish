# Chat list

The list on the left holds the chats of all your projects and computers. `Ctrl+B` hides and shows it.

## Order and groups

The sections are **Pinned**, **Active**, **Snoozed** and **Settled**. With **Settings → General → Working section** on, chats whose agent is busy get a section of their own.

- Drag a chat to change its place, or to pin or settle it.
- `Ctrl+Shift+P` pins the open chat.
- Drop files on a chat to attach them to its next message. Drop folders on the list to add them as projects.
- The filter above the list shows only some projects, or only some of your computers.
- To collect chats in named groups, turn on **Thread groups** in **Settings → Labs**. Then use **Add to group** in a chat's menu.
- **Boring sidebar** in Labs groups the list by project instead.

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

Messages you started and did not send stay in the list as drafts until you discard them. A project can have several.

To jump between the chats you had open last, give **Thread: Recent: Next** a shortcut with `Ctrl` in **Settings → Keybindings**. While you hold `Ctrl`, a list shows where letting go leads.

## What needs you

The list says what each chat is doing: **Working**, **Approval** and **Input** when the agent waits for you, **Limited** at a usage limit, **Failed**, or **Done** when there is an answer you have not read. **Mark unread** in the menu sets it back to unread.

For messages from the system or a sound, set **Settings → General → Thread notifications**. **Only when a thread needs you** leaves out the chats that just finished.

## Links

**Copy link** in the menu gives an address that opens the chat in Vanish on this computer.
