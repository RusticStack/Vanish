# Accounts

Choose **Claude Code**, **Codex**, **Antigravity**, **Devin** or **Grok Build** in **Settings → Providers**. Each of [your computers](other-computers.md) has its own accounts.

## Install and sign in

For Claude Code, Codex and Antigravity, pick an account in the list and scroll to **Setup**.

- **Install** gets the vendor's program if it is missing. **Guide** opens the vendor's own instructions. When a new version is out, **Update** installs it. With **Update programs automatically**, under **Advanced**, Vanish does this by itself when no chat uses the program. Antigravity needs its program `agy` in version 1.5.30 or newer.
- **Sign in** starts the vendor's own sign-in. For Claude you paste the code the page shows. For Codex you use the browser, a code on another device, or an API key. For Antigravity you sign in with a Google account and paste the code the page shows. To pay by use instead, choose another **Sign-in method** under **Program settings** and enter the key there.

Vanish never reads or stores your login. Only an API key for Antigravity is saved in Vanish, and never shown again. An agent that is installed can still be off: turn it on with the switch in the list.

## Devin and Grok Build

Devin and Grok Build are off by default. Turn on the one you want in **Settings → Providers**. **Set up all** skips them. If **Install** appears, it runs the vendor’s installer on the computer that runs your chats.

1. Open a terminal on that computer, even if you are using Vanish on your phone.
2. Run `devin auth login` for [Devin](https://docs.devin.ai/work-with-devin/devin-cli) or `grok login` for [Grok Build](https://docs.grok.com/build/overview). Complete the vendor’s sign-in there.
3. Press **Refresh** under **CLI account** and choose a model in the chat.

If Vanish cannot find the program, enter its path under **Program settings**. On Windows choose `devin.exe` or `grok.exe`. The `grok-build` command opens the editor. On Linux use the executable that runs `devin acp` or `grok agent stdio`.

Each uses the current profile of its own terminal program. Manage sign-in and updates there. Models, reasoning options and commands come from the program. Some choices appear only after you start a chat with that model. When the program declines an option, choose one it offers and send the message again.

On Windows, Devin needs Git Bash from [Git for Windows](https://gitforwindows.org/) to run shell commands. Vanish shows the command and its working folder for approval unless Devin is in **Full access**. In **Plan** mode Vanish declines terminal commands. Stopping the turn also closes its terminals.

For Grok Build, put a skill at the start of your message. The skill picker uses the names Grok reports for that folder. Its workflows appear as slash commands. When Grok asks a question, you can select the choices it offers or type a reply.

## Several accounts

For Claude Code, Codex and Antigravity, press **Add account**, choose the provider, and give the account a name and a color. Each account has its own folder, so signing in to one does not sign the others out. Every Antigravity account follows the instructions, rules and skills you keep for all projects in `~/.gemini`.

- **Use for new chats** makes an account the one that new chats start with. **Let Vanish choose** takes that back.
- Choose a project in **Accounts for** to turn accounts on or off for that project only.
- In a chat, change the account in the model list. The chat goes on with the other account.

Vanish never changes the account by itself. When a limit is reached, you decide what happens: see [Usage](usage.md).

**Remove** takes an account out of Vanish. The vendor's folder and your chats stay.

## Models

Under **Models**, mark favorites with the star, hide models you do not use, and change their order. For Claude and Codex, **Add model** adds one by its id.

In **Settings → Threads**, **Model** sets what new chats start with.

## Titles, commit messages, branch names

Vanish asks a model for short texts. Choose it in **Settings → Threads → Text generation model**. If its account is off or signed out, the account of the chat is used. **Writer model** in **Settings → Source control**, under **Advanced**, can use another one for commit messages and branch names.

Only Claude Code and Codex write these texts. If neither is available, a chat takes its name from the first words of its message and you write commit messages yourself.

## Program settings

Claude Code, Codex and Antigravity have settings for their programs, such as the **Program path**, the **Account folder** and **Launch arguments**, and a list of environment variables. A variable marked as sensitive is never shown again.

For Claude Code, set the account variable `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE` to `1` to request [Code Mode](https://code.claude.com/docs/en/code-mode) or `0` to turn it off. Leave it unset to follow Claude’s own settings. An explicit `--settings` argument takes precedence. The change applies when Claude next starts.

Codex accounts keep their history in the **Shared folder**. Only the sign-in is in the **Account folder**. That way a chat keeps its Codex history when you go on with another Codex account.
