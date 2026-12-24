# Devices

See and control an Android emulator or phone next to the chat. Agents can use the same devices when you let them.

The devices are those of the computer where the project is. With a project on a server, that is the server's computer.

## Start

Open the right panel, choose **Device** and press **Turn on devices**. There you also choose whether agents may use them. Both can be changed later in **Settings → Devices**.

Vanish uses the Android SDK that is installed on the computer and downloads nothing. **Settings → Devices** shows what was found and what is missing.

- **Emulators** need the SDK's Platform-Tools and Android Emulator, and a virtual device. Android Studio installs all three: **SDK Manager** and **Device Manager**.
- **Phones** need only Platform-Tools. Turn on **USB debugging** in the phone's developer options, connect it, and confirm **Allow USB debugging** on its screen.

If the SDK lies in an unusual folder, set `ANDROID_HOME` to it and restart Vanish on that computer.

## Use a device

Click, drag, scroll and type on the screen. **Ctrl+V** pastes your text. **Shift+Esc** takes the keyboard back from the device.

The buttons beside the screen are Back, Home, recent apps, turning, dark mode, text size and a screenshot, which goes into your message. **Device tools** has more:

- open a link, start, restart or stop an app
- reduced motion, network, permissions of the app in front
- the location, for emulators
- boxes around the elements that accessibility services see

Closing the tab ends the picture and leaves the device on. **Turn off** in the menu turns an emulator off.

**Float over chat** keeps the screen in sight while the panel is closed.

## Agents

With **Agents can use devices**, agents can see the screen, tap, type, install an `.apk` and read the log. A project can have its own setting. An agent that is already at work notices the change the next time it starts.

A device that an agent opens floats over the chat. To see it in the right panel instead, turn off **Settings → Browser → Auto-show floating preview**.
