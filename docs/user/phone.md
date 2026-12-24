# Vanish on the phone

The Android app shows the chats of your computers: read them, write to them, approve, answer questions, and look at files, changes, terminals and usage. The agents go on running on the computer. The phone stores no projects and starts no agents itself.

## Connect it

1. Install Tailscale on the phone and on the computer, and sign in with the same user on both.
2. Keep Vanish running on the computer. **Settings → Environments** there shows under **Tailscale** the name it is on as.
3. Open Vanish on the phone and enter that name, or the address that starts with 100. Press **Connect**.

If it does not get through, the phone says how far it came: whether the phone is online, whether Tailscale is on, whether the computer answers, and whether Vanish runs on it.

More computers are added in **Settings → Environments**. Removing one there takes its chats off the phone. They stay on the computer.

## Notifications

After the first connection Vanish asks whether you want to hear from your agents while the app is closed. The phone then keeps one quiet connection to your computers, and Android shows a small notice for it. You can change this in **Settings → Notifications**:

- **Notifications**: off means that the phone hears nothing until you open Vanish.
- **Only when an agent needs you**: only approvals, questions and failures.
- **Sound**: off means that they show without a sound or vibration.
