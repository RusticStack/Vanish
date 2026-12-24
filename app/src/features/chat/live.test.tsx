// The chat on a real server that answers with the replay agent. It needs VANISH_SERVER and the
// project and chats "chat-command", "chat-slow" and "chat-fail"; a plain `nsh test` skips it.
import { expect, open, test } from "nsh/test";
import { Live } from "vanish-native";

const live = Live.fixtures() ? test.skip : test;

async function chat(title: string) {
  const app = await open("../../../App.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, threadPanelOpen: false }) },
  });
  await app.waitFor(`role:button[${title}]`, { timeout: 15_000 });
  await app.press(`role:button[${title}]`);
  await app.waitFor(`role:header[${title}]`);
  return app;
}
type App = Awaited<ReturnType<typeof chat>>;
const send = async (app: App, text: string) => {
  await app.type("id:message", text);
  await app.keyboard.press("enter");
};

live("a message becomes a working line, then an answer under its fold", async () => {
  const app = await chat("chat-command");
  await app.waitFor("text:/^You wrote: And a second one/", { timeout: 15_000 });
  const text = `Hello ${Date.now() % 100_000}`;
  await send(app, text);
  await app.waitFor("text:/^Working/", { timeout: 15_000 });
  await app.waitFor(`text:/^You wrote: ${text}/`, { timeout: 20_000 });
  await app.waitFor("text:/^Working/", { state: "gone", timeout: 20_000 });
  const folds = app.texts("text:/^Worked for/").length;
  expect(folds > 0).toBe(true);
  await app.press(`role:button[/^Worked for/] >> nth=${folds - 1}`);
  await app.press("role:button[/^Ran count to three/]");
  await app.waitFor("exit 0");
}, 90_000);

live("a slow answer grows, and Stop ends it", async () => {
  const app = await chat("chat-slow");
  await send(app, "Take your time.");
  await app.waitFor("text:/^You wrote: Take your time/", { timeout: 20_000 });
  await app.press("role:button[Stop]");
  await app.waitFor("You stopped the agent", { timeout: 20_000 });
}, 90_000);

live("a turn that failed says why and can be tried again", async () => {
  const app = await chat("chat-fail");
  await app.waitFor("role:button[Retry]", { timeout: 15_000 });
  await app.press("role:button[Retry]");
  await app.waitFor("text:/^Working/", { timeout: 15_000 });
}, 90_000);

live("a chat goes on from an earlier message", async () => {
  const app = await chat("chat-reply");
  await app.waitFor("text:/^You wrote: /", { timeout: 15_000 });
  await app.press("role:button[Edit from here]");
  await app.waitFor("role:dialog");
}, 90_000);
