// The app while a WSL distribution has work, another one has none and this computer has none.
import { mount } from "nsh";
import { provideClient } from "../shell/client";
import { fixtureClient } from ".";

const nothing = { unknown: false, service: false, agents: 0, schedules: 0, workflows: 0, watches: 0, devices: 0 };
provideClient(
  fixtureClient({
    quitEffects: [
      { ...nothing, server: "local" },
      { ...nothing, server: "wsl-Debian", distribution: "Debian" },
      { ...nothing, server: "wsl-Ubuntu", distribution: "Ubuntu", agents: 1, schedules: 2 },
    ],
  }),
);
const { Shell } = await import("../shell/Shell");
mount(Shell);
