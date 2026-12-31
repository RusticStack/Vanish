# Vanish privacy policy

Vanish is a companion for working with coding agents on your computers. RusticStack develops Vanish. You can contact us at [hello@rusticstack.com](mailto:hello@rusticstack.com) with privacy questions or requests.

## What stays on your devices

Vanish has no account service, advertising or analytics. RusticStack does not operate a server for your projects or conversations. The Android app keeps settings, saved computer names and addresses, recent activity, drafts, attachments and cached conversation data in app storage. Your computer keeps project files, sessions, messages, settings and local diagnostics. The phone can show information from your computer, including file contents, terminal output, account labels, usage and the results of agent actions.

The optional offline sample uses example projects in a separate workspace. Practice messages stay on the phone for that visit. Sample settings and unsent drafts can remain in the app's local cache. The sample does not connect to your computers or start a notification service.

## Connecting a phone

You install Tailscale separately. Vanish uses its private network to reach your computers. The Vanish server asks the installed Tailscale program whether the connecting device belongs to the same user. The phone does not need your Tailscale password.

While the connection form is visible, the phone checks its VPN addresses and individual Tailscale routes for Vanish. A computer starting Vanish, changing network or refreshing Environments may announce its Vanish port to your online Android devices on Tailscale. Discovery requests reveal the phone's network address to the devices contacted. Vanish asks for a computer's name and environment identifier before offering it. You decide which computer to add.

After you connect, messages, commands, approvals and files you choose to send go to that computer over Tailscale's encrypted connection. If you enable notifications, the app can keep the connection open in the background. Android can display conversation information on the lock screen according to your notification settings.

## Other services you choose

The coding tools on your computer communicate with their providers using their own software and accounts. Your prompts, code, attachments and tool output may reach the provider you choose. Vanish does not copy their login files. When you use integrations such as Git hosting, SSH, a browser or another app's share action, the selected service or recipient receives the information needed for that action. Their own privacy terms apply.

Google Play handles updates for copies installed from Google Play. Standalone copies can obtain signed updates from public GitHub releases through your computer. When you open a public link or download an update, the website receives the network information normally sent with the request.

## Retention and deletion

Your data stays on your devices until you remove it or a local cache expires. Remove a computer under **Settings → Computers** to disconnect it and remove its chats from the phone. Clear Vanish's app storage in Android settings or uninstall the app to remove local app data, including unsent drafts. Files you saved outside the app remain where you saved them.

Removing the phone app leaves your computer's data intact. Manage chats and files on the computer separately. Original Orca and vendor histories, backups and any information already shared with other services remain under your control or the relevant provider's retention rules.

If you email us, we use your address and message to respond. You can ask us to delete that correspondence at the same address. Please leave credentials, private code and chat contents out of support requests.
