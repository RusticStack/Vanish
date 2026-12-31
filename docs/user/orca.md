# Moving over from Orca

If you used Orca on this computer, Vanish can take over your projects, chats, accounts and servers. It only reads from Orca. Nothing there is changed, and you can go on using it.

Vanish offers this on the first start. Later, go to **Settings → Import**.

Without Orca on the computer, the same page offers the chats you had with Claude Code and Codex themselves. Those of the last 30 days are ticked.

## What moves

- **Accounts** are used where they are, so you stay signed in. The login files are never opened. Some accounts need one new sign-in in Vanish, and the page says which.
- **Projects** stay in their folders.
- **Chats** of Claude Code, Codex and Antigravity can be continued. Vanish shows the last part of a long chat, while the agent still has its own record of it.
- **Servers** are added to your computers. Nothing is installed on them until you connect.

Under **Not moved** you see what Vanish cannot use, with the reason. Among these are chats and projects that live on an SSH server, accounts in WSL, and chats of other agents.

## How to do it

1. Tick what you want. Search helps with a long list.
2. Press **Move over**. **Stop** ends it early, and what was moved stays.
3. Check **Added**, **Not taken** and **Failed** for the result of each item.

You can do it again at any time. It adds what is missing, and brings chats up to date that you have not continued in Vanish. What you removed in Vanish comes back only when you tick it.

## Keeping chats that cannot be continued

If a folder is gone or a chat has no project, you can still tick the chat to keep its history. To select the whole **Not in a project** group, clear the search and tick the box beside the group. Chats you deleted in Vanish stay out unless you select them individually.

These histories appear with chats started without a project. They never reopen the old agent session. Vanish keeps up to 200 messages, including the first request when available, and marks shortened histories. Keep the originals if you need every message.

## A chat that is open in Orca

Two programs must not write one chat. Close it in Orca and press **Look again**, or tick **Take a copy**. The copy and the chat in Orca then go their own ways.

## Before you remove Orca

The page marks accounts whose sign-in lies in Orca's data folder. Keep that folder, or add those accounts again in Vanish first. Removing such an account inside Orca also ends its sign-in in Vanish.
