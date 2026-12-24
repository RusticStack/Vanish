// The terminal on a real server and a real shell: scripts/terminal-live.mjs. Without a server it is
// skipped, as a plain `nsh test` has none.
import { expect, open, test } from "nsh/test";
import { Live } from "vanish-native";

// Letters reach a view of its own only on a real platform, so the script runs this with --target,
// where the test itself has no module to ask.
const invented = () => {
  try {
    return Live.fixtures();
  } catch {
    return false;
  }
};
const live = invented() ? test.skip : test;

const connected = async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: { "vanish.settings": JSON.stringify({ introSeen: true, confirmTerminalClose: false }) } });
  await app.waitFor("role:button[Terminal chat]", { timeout: 60_000 });
  return app;
};
type App = Awaited<ReturnType<typeof connected>>;
const terminals = async (app: App) => {
  await app.keyboard.press("ctrl+j");
  await app.waitFor("label:Terminal 1", { timeout: 30_000 });
};
const start = async () => {
  const app = await connected();
  await app.press("role:button[Terminal chat]");
  await terminals(app);
  return app;
};

const keys: Record<string, string> = { " ": "space" };
const type = async (app: App, line: string) => {
  for (const letter of line) await app.keyboard.press(keys[letter] ?? letter);
};
const run = async (app: App, line: string) => {
  await type(app, line);
  await app.keyboard.press("enter");
};
/** Gives the keyboard back to the shell while the search stays open. */
const click = (app: App) => app.drag("role:region[Terminal drawer]", { x: 0, y: 0 });
/** Looks for text on the screen and in the history: how often it is there. */
const find = async (app: App, text: string) => {
  await app.keyboard.press("ctrl+shift+f");
  await app.waitFor("role:search[Find in terminal]");
  await app.clear("label:Find in terminal");
  await app.type("label:Find in terminal", text);
};
const found = (app: App) => Number(app.texts().find((one) => /^\d+\/\d+$/.test(one))?.split("/")[1] ?? 0);

live("a shell answers, ends with its code and starts again", async () => {
  const app = await start();
  await run(app, "echo one-two");
  await find(app, "one-two");
  await app.waitUntil(() => found(app) >= 2, { timeout: 30_000 });
  await app.keyboard.press("escape");
  await run(app, "exit 3");
  await app.waitFor("The shell ended with code 3.", { timeout: 30_000 });
  await app.press("role:button[Restart]");
  await app.waitUntil(() => !app.shows("The shell ended with code 3."), { timeout: 30_000 });
});

live(
  "the terminals of an unsent chat are there once it is sent, and an action ends with its chat",
  async () => {
    const app = await connected();
    await app.keyboard.press("ctrl+n");
    await app.press("id:model");
    await app.type("label:Search models", "Repeats the message");
    await app.keyboard.press("enter");
    await terminals(app);
    await run(app, "echo before-sending");
    await app.type("id:message", "Look at the terminal");
    await app.press("id:send");
    await app.waitFor("You wrote: Look at the terminal", { timeout: 60_000 });
    await find(app, "before-sending");
    await app.waitUntil(() => found(app) >= 2, { timeout: 30_000 });
    await app.keyboard.press("escape");

    // The action runs until the chat settles.
    await app.press("role:button[Run Serve]");
    await app.waitFor("role:tab[Terminal 2]", { timeout: 30_000 });
    await app.drag("id:message", { x: 0, y: 0 });
    await app.keyboard.press("ctrl+k");
    await app.type("label:Commands", "settle thread");
    await app.keyboard.press("enter");
    await app.waitUntil(() => !app.shows("role:tab[Terminal 2]"), { timeout: 60_000 });

    // The next new chat begins with none of them.
    await app.keyboard.press("ctrl+n");
    await app.waitUntil(() => !app.shows("role:region[Terminal drawer]"));
    await terminals(app);
    await find(app, "before-sending");
    await app.waitFor("No results");
  },
  180_000,
);

live(
  "a program that prints a lot neither stops the app nor the keyboard",
  async () => {
    const app = await start();
    const printing = async () => {
      await click(app);
      await run(app, "node print.mjs");
    };
    // The test host itself needs some time for each step, so what counts is the difference to an app at rest.
    const pace = async (goesOn: (steps: number) => boolean) => {
      const gaps: number[] = [];
      while (goesOn(gaps.length)) {
        const asked = performance.now();
        await app.wait(10);
        gaps.push(performance.now() - asked);
      }
      return gaps.sort((a, b) => a - b);
    };
    const middle = (times: number[]) => `${times[times.length >> 1]!.toFixed(1)} ms (median), ${times.at(-1)!.toFixed(1)} ms (slowest)`;

    // The app's own timer tells how long anything kept its thread.
    const rest = await pace((steps) => steps < 100);
    await find(app, "THE-END");
    const began = performance.now();
    await printing();
    const gaps = await pace(() => {
      if (performance.now() - began > 300_000) throw new Error("the end never came");
      return found(app) === 0;
    });
    console.log(`MEASURED big.txt printed in ${((performance.now() - began) / 1000).toFixed(1)} s; a timer of 10 ms meanwhile: ${middle(gaps)}, at rest: ${middle(rest)}`);

    // Ctrl+C is heard in the middle of the flood. A press returns when the app has come to rest.
    await printing();
    await app.wait(500);
    const stopped = performance.now();
    await app.keyboard.press("ctrl+c");
    await run(app, "echo stopped-now");
    await find(app, "stopped-now");
    await app.waitUntil(() => found(app) >= 2, { timeout: 60_000 });
    console.log(`MEASURED Ctrl+C to the answer of the next command: ${(performance.now() - stopped).toFixed(0)} ms`);

    // Every letter typed afterwards arrives, the last one too.
    await find(app, "q");
    await click(app);
    const before = found(app);
    await type(app, "q".repeat(30));
    await app.waitUntil(() => found(app) === before + 30, { timeout: 30_000 });
    expect(gaps.at(-1)!).toBeLessThan(1000);
  },
  600_000,
);
