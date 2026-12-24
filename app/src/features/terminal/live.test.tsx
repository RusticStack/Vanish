// The terminal on a real server and a real shell. Without a server it is skipped, as a plain
// `nsh test` has none; the project "demo" holds a file big.txt that ends with THE-END.
import { expect, open, test } from "nsh/test";
import { Live } from "vanish-native";

const live = Live.fixtures() ? test.skip : test;

const start = async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: { "vanish.settings": JSON.stringify({ introSeen: true }) } });
  await app.waitFor("role:button[Terminal chat]", { timeout: 60_000 });
  await app.press("role:button[Terminal chat]");
  await app.keyboard.press("ctrl+j");
  await app.waitFor("label:Terminal 1", { timeout: 30_000 });
  return app;
};
type App = Awaited<ReturnType<typeof start>>;

const keys: Record<string, string> = { " ": "space" };
const type = async (app: App, line: string) => {
  for (const letter of line) await app.keyboard.press(keys[letter] ?? letter);
};
const run = async (app: App, line: string) => {
  await type(app, line);
  await app.keyboard.press("enter");
};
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

live("a program that prints a lot neither stops the app nor the keyboard", async () => {
  const app = await start();
  await run(app, "echo ready-now");
  await find(app, "ready-now");
  await app.waitUntil(() => found(app) >= 2, { timeout: 30_000 });
  await app.keyboard.press("escape");
  const began = performance.now();
  await run(app, "cmd /c type big.txt");
  // While it prints, the rest of the app answers: the longest time a press needs.
  let slowest = 0;
  const waits: number[] = [];
  await find(app, "THE-END");
  while (found(app) === 0) {
    const pressed = performance.now();
    await app.keyboard.press("ctrl+b");
    await app.keyboard.press("ctrl+b");
    const took = (performance.now() - pressed) / 2;
    waits.push(took);
    slowest = Math.max(slowest, took);
    if (performance.now() - began > 300_000) throw new Error("the end never came");
    await app.wait(50);
  }
  const all = performance.now() - began;
  waits.sort((a, b) => a - b);
  console.log(`MEASURED big.txt printed in ${(all / 1000).toFixed(1)} s; a key meanwhile: median ${waits[waits.length >> 1]!.toFixed(1)} ms, slowest ${slowest.toFixed(1)} ms of ${waits.length}`);
  await app.keyboard.press("escape");
  // From a key to its echo in the history of the screen, as the search sees it.
  await run(app, "echo done-now");
  const echoes: number[] = [];
  await find(app, "qqq");
  for (let round = 1; round <= 10; round += 1) {
    await app.press("label:Terminal 1");
    const pressed = performance.now();
    await type(app, "qqq");
    await app.waitUntil(() => found(app) >= round, { timeout: 30_000 });
    echoes.push((performance.now() - pressed) / 3);
  }
  echoes.sort((a, b) => a - b);
  console.log(`MEASURED a typed letter is echoed after ${echoes[5]!.toFixed(1)} ms (median), ${echoes[9]!.toFixed(1)} ms (slowest)`);
  expect(slowest).toBeLessThan(1000);
});
