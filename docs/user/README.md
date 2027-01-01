# Vanish

Vanish lets you work with Claude Code, Codex, Antigravity, Devin and Grok Build. The agents run on Windows or Linux, and an app for Android shows their chats on the phone. Each agent is its vendor's own program and uses your own account. A small server on your computer runs them, so they can go on working when you close the app: **Settings → General → Quitting while something runs** decides.

## First steps

1. **Open Vanish.** On the first start it goes through three dialogs, and you can skip each one: **Set up your agents**, **Move over from Orca** or **Take over your chats** (only when there is something to take over) and **Add your first project**. To see them again, go to **Settings → About → First steps** and press **Open**.
2. **Connect an account.** In **Settings → Providers**, pick an agent, install its program if it is missing, and sign in. Devin and Grok Build use the sign-in from their terminal programs. One account is enough. See [Accounts](accounts.md).
3. **Add a project.** A project is a folder your agents work in. Open the command palette with `Ctrl+K` and choose **Add project…** for a folder on your disk or an empty new one, or **Clone repository…** for one from Git.
4. **Start a chat.** Press `Ctrl+N`, choose the model and what the agent may do, write what you want, and press `Enter`. See [Chats](chats.md).

The app also calls a chat a **thread**. It is the same thing.

There is no account to make for Vanish. Your projects and chats stay on the computers you use. What you send to an agent goes to that agent's vendor, as it does when you use its program in a terminal.

## All pages

- [Install and update](installing.md): Windows, Linux and the phone, and a whole computer with one line.
- [Accounts](accounts.md): install an agent, sign in, use several accounts, choose models.
- [Usage](usage.md): limits of your plans, and what your work would cost.
- [Chats](chats.md): start a chat, permissions, attachments, follow-ups, plans, rewinding, side chats.
- [Chat list](chat-list.md): order, pin, snooze, settle, archive, search, notifications.
- [Files and Git](files-and-git.md): read and edit files, review changes, commit, push, worktrees, pull requests.
- [Terminal](terminal.md): terminals, project actions, dev servers.
- [Browser](browser.md): look at pages beside a chat and send notes about them.
- [Devices](devices.md): see and control an Android emulator or phone beside a chat.
- [Workflows and scheduled tasks](workflows.md): work that starts by itself, with the file format.
- [Project file](project-file.md): what `vanish.json` in a project can set.
- [Secrets and tools](secrets-and-tools.md): keys, MCP servers, skills, and what agents can do in Vanish.
- [Other computers](other-computers.md): your other PCs over Tailscale, and servers over SSH.
- [Phone](phone.md): the Android app, and its notifications.
- [Moving over from Orca](orca.md): take your projects, chats and accounts with you. Also for chats of Claude Code and Codex without Orca.
- [Command line](command-line.md): the `vanish` program and its data folder.
- [Keyboard](keyboard.md): the shortcuts and how to change them.
- [Troubleshooting](troubleshooting.md): logs, diagnostics, disk space, agents that do not start.
