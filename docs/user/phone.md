# Vanish on the phone

The Android app shows the chats of your computers: read them, write to them, approve, answer questions, and look at files, changes, terminals and usage. The agents go on running on the computer. The phone stores no projects and starts no agents itself.

## Try it without a computer

On the first screen, tap **Try a sample workspace**. Open **Refactor the event queue** to try sending a message, or **Add rate limits to the public routes** to review a command and a file change. The projects and replies are examples. No command runs, and no message goes to an agent. The **Offline sample** label stays above the pages.

Tap **Exit sample** or go back from the chat list to return to the connection form. Practice messages last for that visit. The sample keeps its settings and drafts separate from your own.

## Connect it

1. Install Tailscale on the phone and on the computer, and sign in with the same user on both.
2. Keep Vanish running on the computer, or let its server [start with the computer](command-line.md#start-with-the-computer). **Settings → Environments** on the computer shows under **Tailscale** the name it is on as.
3. Open Vanish on the phone. Tap your computer under **Found on Tailscale** to connect.

Some phones show Vanish only a single route for the whole Tailscale network. If your computer is missing, tap **Look again**, then open Vanish or refresh **Settings → Environments** on the computer while the phone is looking. You can always enter the computer's Tailscale name or address and press **Connect**.

Vanish looks for up to 25 seconds while you add a computer. It only saves a computer you select. A computer announces its port to your online Android devices when it comes online or you refresh Environments. These announcements use UDP port 8264 inside Tailscale. They carry no chats or account details.

If it does not get through, the phone says how far it came: whether the phone is online, whether Tailscale is on, whether the computer answers, and whether Vanish runs on it.

More computers are added on the phone in **Settings → Computers**. Removing one there takes its chats off the phone. They stay on the computer.

Hold the app's icon on the home screen for a new chat and the chats you opened last.

## Write from the phone

Add photos from the camera or the gallery to a message. Another app can also share text, links and files to Vanish: choose the chat, and they stand in its message field.

What you send while the computer is away waits on the phone with the model, modes and fresh-session choice you picked. **Cancel** takes it back. When Vanish is open and the same computer reconnects, it checks the draft and attachments before sending. If the draft changed, a file is missing or an older message lacks those choices, review the message before sending it again.

To decline a request, reconnect first. If you type a reason while offline, it stays in the field.

Swipe a chat in the list to the left or right to act on it. **Settings → General** on the phone has **Swipe left** and **Swipe right**, where you choose what each does.

## Notifications

After the first connection Vanish asks whether you want to hear from your agents while the app is closed. The phone then keeps one quiet connection to your computers, and Android shows a small notice for it. You can change this in **Settings → Notifications**:

- **Notifications**: off means that the phone hears nothing until you open Vanish.
- **Only when an agent needs you**: only approvals, questions and failures.
- **Sound**: off means that they show without a sound or vibration.

While you work at the computer, the phone stays quiet about that computer's chats: a Vanish window is in front there, and you used it in the last two minutes. When you leave, the phone tells you once what still needs you, and what ended after you left. What you answered or opened in the meantime it does not mention.

A notification goes away by itself when you open its chat, on this device or on another one. An approval or a question stays on your other devices until it is answered.
