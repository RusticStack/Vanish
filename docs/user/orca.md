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
3. Look at the result: **Added**, **Not taken** and **Failed**, with a reason for each.

You can do it again at any time. It adds what is missing, and brings chats up to date that you have not continued in Vanish. What you removed in Vanish comes back only when you tick it.

## A chat that is open in Orca

Two programs must not write one chat. Close it in Orca and press **Look again**, or press **Take a copy**. The copy and the chat in Orca then go their own ways.

## Before you remove Orca

The page marks accounts whose sign-in lies in Orca's data folder. Keep that folder, or add those accounts again in Vanish first. Removing such an account inside Orca also ends its sign-in in Vanish.
