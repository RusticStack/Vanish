// What quitting the app does to the agents of this computer, with the real server:
// `bash scripts/quit-test.sh` runs one test after the other on the same data folder and looks at the
// server in between. A plain `nsh test` skips them.
import { expect, open, test, type App } from "nsh/test";
import { Live } from "vanish-native";

const real = (() => {
  try {
    return Live.fixtures() ? test.skip : test;
  } catch {
    // Under --target only the app has the module, and only the script runs this file that way.
    return test;
  }
})();

const start = (agentsOnQuit: "ask" | "stop") =>
  open("./App.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, agentsOnQuit }) },
  });

/** The last step the agent of the open chat has written about. */
const lastStep = (app: App) => Math.max(0, ...app.texts().map((text) => Number(/^Step (\d+):/.exec(text)?.[1] ?? 0)));

async function openChat(app: App) {
  await app.waitUntil(() => app.shows("role:button[Good morning]") || app.shows("role:button[Working]"));
  if (!app.shows("role:button[Good morning]")) await app.press("role:button[Working]");
  await app.waitFor("role:button[Good morning]");
  await app.press("role:button[Good morning]");
  await app.waitFor("role:header[Good morning]");
}

real(
  "agents keep running without the app",
  async () => {
    const app = await start("ask");
    await openChat(app);
    await app.type("id:message", "Go on");
    await app.keyboard.press("enter");
    await app.waitUntil(() => lastStep(app) >= 1, { timeout: 30_000 });
    await app.quitRequest();
    await app.waitFor("role:dialog[An agent is still working]");
    await app.press("role:button[Keep running and quit]");
    await app.waitUntil(() => app.quit());
  },
  120_000,
);

real(
  "agents stop with the app",
  async () => {
    const app = await start("stop");
    await openChat(app);
    // The first test saw one or two steps; the others were made while no app was there.
    await app.waitUntil(() => lastStep(app) >= 3, { timeout: 10_000 });
    expect(app.shows("Go on")).toBe(true);
    await app.quitRequest();
    await app.waitUntil(() => app.quit(), { timeout: 60_000 });
  },
  120_000,
);
