// Android emulators and phones of the servers' computers.
import { page } from "./types";

export const devices = page("devices", [
  {
    title: "Android devices",
    entries: [
      {
        id: "device-support",
        title: "Use devices",
        description: "See and control the emulators and phones of the server's computer in the right panel. Vanish uses the Android SDK that is installed there and downloads nothing.",
        terms: "android emulator phone mobile avd adb sdk usb debugging",
        kind: "switch",
        server: "enableDeviceSupport",
      },
      {
        id: "agent-device-access",
        title: "Agents can use devices",
        description: "Let agents see the screen, tap, type, and install apps. Projects can override it. An agent at work notices a change the next time it starts.",
        terms: "android tools automation mcp emulator phone",
        kind: "switch",
        server: "enableAgentDeviceAccess",
      },
    ],
  },
]);
