# Other computers

Vanish can show the projects and chats of several computers in one window. The agents run on the computer where the project is. Everything about this is in **Settings → Environments**.

With more than one computer, the chat list shows all of them, and **Run on** in a new chat says where it works. Under **New chats**, **Choose the computer automatically** lets Vanish pick, and you say for each computer whether it is preferred, used less often, or only used when you choose it.

## Your other PCs

Vanish uses [Tailscale](https://tailscale.com) to reach your other PCs. There is no sign-in to Vanish and nothing to open in your router.

1. Install Tailscale on both computers and sign in with the same user.
2. Start Vanish on the other computer.
3. It shows under **Your other computers**. Turn its switch on.

The other computer is reachable for as long as Vanish's server runs there. When you quit the app there while it is connected, Vanish asks whether the server goes on. **Let them go on** in **Settings → General → Quitting while something runs** answers that for good. The server can also [start with that computer](command-line.md#start-with-the-computer), before anybody opens the app.

Only devices that are signed in to Tailscale as you can connect. Computers with a Tailscale tag are not shown.

**Run agents on this computer** controls the server of the PC you sit at. Turning it off stops its agents and terminals, and hides it from your other devices.

## Servers over SSH

A rented machine or a computer at work can run your agents too. They keep working when you close the app.

**What it needs:** Linux on x64 or arm64, an SSH access you already use, and in the server's SSH settings permission for `AllowStreamLocalForwarding`, which is usually on.

1. Connect to it once with `ssh` in a terminal, so that its key is known.
2. In **Settings → Environments**, press **Add server**. Enter a name from your SSH config, or an address with user name and port.
3. Vanish says what it found and what it will do. If Vanish is not there, it copies its program into `~/.vanish` of your user and changes nothing else.
4. Give it a name and press **Connect**.

Vanish uses the `ssh` program of your computer, with its config, keys and agent. When `ssh` asks for a password, a passphrase or a code, a dialog shows the question. The answer goes to `ssh` and is not saved.

The agents need their own programs and sign-ins on the server. Choose the server in **Settings → Providers** and set them up as on your own PC.

The menu of a server has **Try now**, **Stop Vanish there…** and **Remove…**. Its projects and chats stay on the server and are back when you add it again. **Update** shows when the server runs an older version than the app.

## Linux on a Windows PC

Windows can run Linux in a WSL distribution. **Settings → Environments** lists yours under **Linux on this computer**. Switch one on to use projects and agents in it. Vanish copies its program there, as it does on a server. Switching it off stops the agents in it. When you quit Vanish, its server there ends too and Windows gets the memory back; if something still runs in it, Vanish asks first. **Remove Vanish from it…** in the menu also deletes the program and leaves your projects and chats.

## Move a chat to another computer

Ask the agent to go on with the chat on another of your computers. A card asks you which one and in which project: press **Move** or **Not now**. The conversation and the code go along, also changes that are not committed. The chat here can then only be read.

You can also ask an agent to have a part of its work done by an agent on another computer.

## When it does not connect

Press **Details** at the computer. It says what went wrong and what to try. **Copy details** copies the text. The usual reasons are:

- Vanish does not run on the other PC, or the PC sleeps.
- Tailscale is off on one of the two, or they use different users.
- The key of the SSH server is not known yet: connect once in a terminal.
