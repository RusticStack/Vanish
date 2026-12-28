# Accounts

Vanish works with **Claude Code**, **Codex** and **Antigravity**. Everything about them is in **Settings → Providers**. Accounts belong to a computer: when you use [several computers](other-computers.md), each has its own.

## Install and sign in

Pick an account in the list. Under **Setup**:

- **Install** gets the vendor's program if it is missing. **Guide** opens the vendor's own instructions. When a new version is out, **Update** installs it. With **Update programs automatically**, under **Advanced**, Vanish does this by itself when no chat uses the program. Antigravity needs its program `agy` in version 1.5.30 or newer.
- **Sign in** starts the vendor's own sign-in. For Claude you paste the code the page shows. For Codex you use the browser, a code on another device, or an API key. For Antigravity you sign in with a Google account and paste the code the page shows. To pay by use instead, choose another **Sign-in method** under **Program settings** and enter the key there.

Vanish never reads or stores your login. Only an API key for Antigravity is saved in Vanish, and never shown again. An agent that is installed can still be off: turn it on with the switch in the list.

## Several accounts

Press **Add account**, choose the provider, and give the account a name and a color. Each account has its own folder, so signing in to one does not sign the others out. Every Antigravity account follows the instructions, rules and skills you keep for all projects in `~/.gemini`.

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

Only Claude Code and Codex write these texts. Antigravity does not, because Google's terms do not allow it. If it is the only one that is on, a chat is named after the first words of its message, and you write commit messages yourself.

## Program settings

Each account has settings for its program, such as the **Program path**, the **Account folder** and **Launch arguments**, and a list of environment variables. A variable marked as sensitive is never shown again.

Codex accounts keep their history in the **Shared folder**. Only the sign-in is in the **Account folder**. That way a chat keeps its Codex history when you go on with another Codex account.
