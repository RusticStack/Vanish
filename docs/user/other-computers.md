# Other computers

Vanish can show the projects and chats of several computers in one window. The agents run on the computer where the project is. Everything about this is in **Settings → Environments**.

With more than one computer, the chat list shows all of them, and **Run on** in a new chat says where it works. Under **New chats**, **Choose the computer automatically** lets Vanish pick, and you say for each computer whether it is preferred, used less often, or only used when you choose it.

Automatic choice only applies to an empty new chat. It leaves a draft, an explicit branch
or worktree and a computer you already picked alone. A candidate needs a single matching
project and the same verified account, model, options and permissions. If Vanish cannot
verify them, use **Run on** to pick the computer and check its settings yourself.

The choice uses recent CPU and memory readings, your preferences and work already running.
It excludes machines with less than 1 GiB free, 5% or less memory available or 95% or more
CPU usage. On Linux, free memory also accounts for the hard limits on the agent’s group
and its parent groups. WSL shares its Windows PC's load. A slow or unreachable computer can
miss the comparison. You can still pick it yourself when it reconnects.

## Your other PCs

Vanish uses [Tailscale](https://tailscale.com) to reach your other PCs. There is no sign-in to Vanish and nothing to open in your router.

1. Install Tailscale on both computers and sign in with the same user.
2. Start Vanish on the other computer.
3. It shows under **Your other computers**. Turn its switch on.

[One line in a terminal](installing.md#a-whole-computer-with-one-line) does all of this on a new computer, also on a rented one without a desktop.

The other computer is reachable for as long as Vanish's server runs there. When you quit the app there while it is connected, Vanish asks whether the server goes on. **Let them go on** in **Settings → General → Quitting while something runs** answers that for good. The server can also [start with that computer](command-line.md#start-with-the-computer), before anybody opens the app.

Only devices that are signed in to Tailscale as you can connect. Computers with a Tailscale tag are not shown. Tailscale wants a new sign-in from every device after some months. For a server you can turn that off with **Disable key expiry** on Tailscale's page of your machines.

You install agents and add projects on the other computer from here, with that computer chosen. For private GitHub repositories, cloning by `owner/name` or GitHub pull requests, install `gh` there and run `gh auth login`. For Gitea, use the full repository address and sign in there with `gt auth login` for that instance. Check [the primary and mirror](files-and-git.md#primary-and-mirror) in each clone. If one clone uses SSH and the other HTTPS, the SSH computer can match the web instance through the signed-in account’s `ssh_host` setting. An ambiguous address cannot establish that match.

**Run agents on this computer** controls the server of the PC you sit at. Turning it off stops its agents and terminals, and hides it from your other devices.

## Servers over SSH

A rented machine or a computer at work can run your agents too. They keep working when you close the app.

There are two ways, and one account on a server takes one of them:

- **[The one line](installing.md#a-whole-computer-with-one-line)** is better for a machine that only you use. All your devices reach it through Tailscale, the phone too, and it is there again after a restart. It needs an administrator once, and you update it with a press of **Update** on your main PC.
- **Add server**, described here, is better for a machine you share or may not change. It installs nothing outside your folder and needs no administrator, no Tailscale and no systemd. Other accounts of the machine cannot reach your Vanish there, which they could with the other way. Only computers with your SSH access reach it, it starts when one of them connects, and the app keeps it up to date.

**What it needs:** Linux on x64 or arm64, an SSH access you already use, and in the server's SSH settings permission for `AllowStreamLocalForwarding`, which is usually on.

1. Connect to it once with `ssh` in a terminal, so that its key is known.
2. In **Settings → Environments**, press **Add server**. Enter a name from your SSH config, or an address with user name and port.
3. Vanish says what it found and what it will do. If Vanish is not there, it copies its program into `~/.vanish` of your user and changes nothing else.
4. Give it a name and press **Connect**.

Vanish uses the `ssh` program of your computer, with its config, keys and agent. When `ssh` asks for a password, a passphrase or a code, a dialog shows the question. The answer goes to `ssh` and is not saved.

The agents need their own programs and sign-ins on the server. Choose the server in **Settings → Providers** and set them up as on your own PC.

The menu of a server has **Try now**, **Stop Vanish there…** and **Remove…**. Its projects and chats stay on the server and are back when you add it again. **Update** shows when the server runs an older version than the app.

If the connection works but Claude setup failed, choose **Try now** on the connected
computer. Vanish retries that worker without restarting the server. With a compact
desktop, the first download needs internet access. Switching off or removing a
computer during an update cancels the pending download and prevents a reconnect.

## Linux on a Windows PC

Windows can run Linux in a WSL distribution. **Settings → Environments** lists yours under **Linux on this computer**. Switch one on to use projects and agents in it. Vanish copies its program there, as it does on a server. Switching it off stops the agents in it. When you quit Vanish, its server there ends too and Windows gets the memory back; if something still runs in it, Vanish asks first. **Remove Vanish from it…** in the menu also deletes the program and leaves your projects and chats.

## Move a chat to another computer

In a chat menu, choose **Continue on another machine…**. If an agent is working, choose
**Move after this turn…** to let it finish, or **Stop, then move…** to confirm a stop first.
Vanish waits for the agent to release the checkout. A new instruction cancels a scheduled
move. A chat can also show a request from the agent with **Move** and **Not now**.

Previously seen computers show **Checking…** while Vanish checks access and the project.
Choose an available computer as soon as it answers. **Refresh** starts a new check and
keeps your note. A disconnected machine cannot take the chat.

Use **Review files** to see a sample of included untracked paths and the exclusions.
The estimate covers working files. Git history, messages, file downloads and attachments
can add more. In a **No project** folder, `.env`, `.env.*` and `node_modules` stay behind
regardless of letter case. In a Git project, tracked files go along even if ignored.
Nonignored untracked files can include work from another editor. Give parallel chats their
own worktrees and keep the checkout steady during the move. If files or instructions change,
check the preview again. Let a rewind finish before moving. The destination uses a separate
checkout. Vanish checks free space where it will stage the upload and keeps at least
8 MiB for recording the move. It also checks
the repository and worktree locations. A full checkout, submodules and large file downloads
can need more room than the bundle shows.

In **Continuation note**, describe what the next agent should do first. You can edit an
agent's suggested instruction. This device keeps each submitted version. If the move stops,
reopen the picker and choose **Use saved note**. Vanish saves any newer text before switching.
**Discard saved note** removes just the selected copy. Once the other computer takes ownership,
the original chat becomes read-only.

Check the destination project, account and model before confirming. With several accounts,
choose the one to use on the other computer. Vanish checks the signed-in account, project and
checkout again before giving the agent the first instruction, even after a restart.
If either computer is running an older version, update both before moving a chat.

When the main PC needs room, turn on **Protect this PC** in its server settings. It slows
new background work during sustained pressure and releases closed chats from memory. It does
not stop active tools or send your work to a different machine. Open the warning below
the chat list to move the current chat, even if the computer cannot say how much that
particular chat uses. You choose the destination and confirm the move.

Open the moved chat to see when its first turn is queued, running or waiting for you.
If the new computer cannot start it, restore the reviewed destination and choose **Retry first turn**
or **Resume** when offered. You can also review the new destination and send a replacement
instruction. Pressing Stop cancels a pending first turn. Resolve it before moving again. A move starts
a fresh session on the destination. It does not transfer a running tool or a login.

You can also ask an agent to have a part of its work done by an agent on another computer.

To cancel a move, press **Stay here**. If the thread may already have arrived, this copy stays
read-only until the other computer answers. Reconnect it and press **Check again** if needed.
If it runs an older Vanish, update it first. You can reopen Vanish later and it remembers the
cancellation. If the move finished first, open the thread on the other computer.

## When it does not connect

If Vanish says an address now reaches a different server, check the address or SSH alias. Restore the original connection to send waiting messages and changes. Relabeling the connection cannot transfer them to a new server. If you meant to replace the server, finish any pending work on the original first, then forget the connection and add the replacement.

Press **Details** at the computer. It says what went wrong and what to try. **Copy details** copies the text. The usual reasons are:

- Vanish does not run on the other PC, or the PC sleeps.
- Tailscale is off on one of the two, or they use different users.
- The key of the SSH server is not known yet: connect once in a terminal.
