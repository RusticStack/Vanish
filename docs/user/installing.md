# Install and update

Every version of Vanish is a release of the private repository on GitHub. Only an account that may see the repository can download it.

## Windows

Run `Vanish-<version>-setup.exe`. It installs for your Windows account and needs no administrator. Vanish is not signed, so Windows may warn you about it: choose **More info**, then **Run anyway**.

`Vanish-<version>-windows-x86_64.zip` is the same without an installer. Unpack it into a folder of your own and start `Vanish.exe`.

To remove Vanish, use **Settings → Apps** in Windows.

## Linux

Unpack `Vanish-<version>-linux-x86_64.tar.gz` and run `./install.sh` in the folder. It installs for your account into `~/.local/opt/Vanish`, without root, and puts Vanish into the menu of your desktop. `~/.local/opt/Vanish/install.sh --remove` removes it again.

## Android

Copy `Vanish-<version>-android-aarch64.apk` to the phone and open it. Android asks once whether the app you open it with may install apps. See [Phone](phone.md) for the first connection.

## Updates

Vanish looks for a new version when you open it or come back to it, at most once a day. **Settings → About → Look now** looks at once. When there is one, **Update** shows at the foot of the chat list, with what is new.

**Update** downloads the new version and waits until no agent on this computer works. Then Vanish starts again with the same chat and windows open. If something goes wrong, the old version stays and says what happened. Your chats are copied before a new version changes how they are stored.

Every version is signed, and Vanish installs only what is signed with its own key, whichever computer it comes through.

**If Vanish does not start any more**, run the installer of the newest version again, or `./install.sh` on Linux. That can be necessary when the power fails in the moment in which an update puts its files in place. Your chats and settings are not touched by it.

Vanish downloads through GitHub's own program `gh`, so install it and run `gh auth login` once. **Settings → Source control** says whether it is signed in.

The phone gets the new version from one of your computers, so it has to be connected to one. Android then asks whether to install it.

[Servers over SSH and Linux on a Windows PC](other-computers.md) get the version of your app as soon as no agent works there. Your other PCs update themselves with their own app. While a computer runs another version, Vanish says so.

## Your data

Your chats and settings are in the folder `.vanish` in your home folder. Installing, updating and removing Vanish leave it alone. Delete it yourself if you want nothing to remain.
