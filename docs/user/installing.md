# Install and update

Every version of Vanish is a [release on GitHub](https://github.com/RusticStack/Vanish/releases).

## A whole computer with one line

This line prepares another PC or a server, so that you can use it from the Vanish on your main PC. Paste it into a terminal there.

Windows 11, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/RusticStack/Vanish/main/setup/windows.ps1 | iex
```

Linux, as the account that shall run your agents, without `sudo` in front:

```sh
curl -fsSL https://raw.githubusercontent.com/RusticStack/Vanish/main/setup/linux.sh | sh
```

If Linux says that there is no `curl`, begin with `wget -qO-` in place of `curl -fsSL`.

It says what it is going to do and asks once. Then it does what is still missing:

1. It installs Git and [Tailscale](https://tailscale.com). An administrator has to allow that: Windows asks you, Linux asks for your password.
2. It installs the newest Vanish and compares it with the checksum of the release. A Linux computer without a desktop gets only the server, and no app in a menu.
3. It lets the server [start with the computer](command-line.md#start-with-the-computer).
4. It starts the sign-in of Tailscale. Use the same user as on your other computers.

After that go back to your main PC. The new computer shows in **Settings → Environments** under **Your other computers**: turn its switch on. Everything else is done from there. **Settings → Providers** installs Claude Code, Codex and Antigravity on it and signs them in. For Devin and Grok Build, [sign in through the terminal](accounts.md#devin-and-grok-build) on the new computer. **Add project…** and **Clone repository…** put your projects there.

It needs Windows on x64, or Linux on x64 or arm64 with systemd. On anything else it says so and changes nothing. For Linux in WSL use [the switch in Vanish](other-computers.md#linux-on-a-windows-pc).

There are two options. `--without-tailscale` leaves Tailscale out, and `--yes` answers the question, for a setup without anybody at the keyboard:

```sh
curl -fsSL https://raw.githubusercontent.com/RusticStack/Vanish/main/setup/linux.sh | sh -s -- --without-tailscale --yes
```

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/RusticStack/Vanish/main/setup/windows.ps1))) -WithoutTailscale -Yes
```

**The same line again** updates Vanish to the newest version and adds what is missing. While an agent works there or the app is open, it leaves the old version in place and says so. Terminals and dev servers that run in Vanish there end with an update, so it does not run in a terminal of Vanish itself.

## Windows

Run `Vanish-<version>-setup.exe`. It installs for your Windows account and needs no administrator. Vanish is not signed, so Windows may warn you about it: choose **More info**, then **Run anyway**.

`Vanish-<version>-windows-x86_64.zip` is the same without an installer. Unpack it into a folder of your own and start `Vanish.exe`.

To remove Vanish, use **Settings → Apps** in Windows.

## Linux

Unpack `Vanish-<version>-linux-x86_64.tar.gz` and run `./install.sh` in the folder. It installs for your account into `~/.local/opt/Vanish`, without root, and puts Vanish into the menu of your desktop. `~/.local/opt/Vanish/install.sh --remove` removes it again.

## Android

Copy `Vanish-<version>-android-aarch64.apk` to the phone and open it. Android asks once whether the app you open it with may install apps. See [Phone](phone.md) for the first connection.

If you joined the closed test on Google Play, install and update Vanish there. Switching between the two editions may require uninstalling the old copy. Send any unsent drafts before you do. See the [privacy policy](privacy.md) for what the phone keeps.

## Updates

Vanish looks for a new version when you open it or come back to it, at most once a day. **Settings → About → Look now** looks at once. When there is one, **Update** shows at the foot of the chat list, with what is new.

**Update** downloads the new version and waits until no agent on this computer works. Then Vanish starts again with the same chat and windows open. If something goes wrong, the old version stays and says what happened. Your chats are copied before a new version changes how they are stored.

Every version is signed, and Vanish installs only what is signed with its own key, whichever computer it comes through.

**If Vanish does not start any more**, run the installer of the newest version again, or `./install.sh` on Linux. That can be necessary when the power fails in the moment in which an update puts its files in place. Your chats and settings are not touched by it.

Updates come from the public releases on GitHub. They need no account, and Vanish tells GitHub nothing about you or your computer.

The standalone APK gets the new version from one of your computers, so the phone has to be connected to one. Android then asks whether to install it.

[Servers over SSH and Linux on a Windows PC](other-computers.md) get the version of your app as soon as no agent works there.

Your other computers wait for a press of **Update**. Vanish shows it over the chat and in **Settings → Environments** when one of them runs an older version than your app. That computer then downloads the version of your app from GitHub, checks its signature and tries it beside the one that runs. It changes over as soon as no agent works there, and is back after a few seconds. If anything goes wrong before that, it stays at its version and Vanish says why. Terminals and dev servers that run in Vanish there end with the update.

This needs a server that [starts with its computer](command-line.md#start-with-the-computer), as [the one line](#a-whole-computer-with-one-line) sets it up. Where there is no **Update**, use the app of that computer or run the line there again.

## Your data

Your chats and settings are in the folder `.vanish` in your home folder. Installing, updating and removing Vanish leave it alone. Delete it yourself if you want nothing to remain.
