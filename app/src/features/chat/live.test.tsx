// The chat on a real server that answers with the replay agent. It needs VANISH_SERVER and
// the chats "chat-command-output", "chat-bench-stream", "chat-failure" and "chat-multi-turn", each
// named after the scene it plays; a plain `nsh test` skips it.
import { open, test } from "nsh/test";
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
  const app = await chat("chat-command-output");
  await app.waitFor("The command printed one JSON line.", { timeout: 15_000 });
  const before = app.texts("text:/^Worked for/").length;
  const text = `Hello ${Date.now() % 100_000}`;
  await send(app, text);
  await app.waitFor(text, { timeout: 15_000 });
  await app.waitUntil(() => app.texts("text:/^Worked for/").length > before, { timeout: 20_000 });
  await app.waitFor("text:/^Working/", { state: "gone", timeout: 20_000 });
}, 90_000);

live("a long answer grows, and Stop ends it", async () => {
  const app = await chat("chat-bench-stream");
  await send(app, "Take your time.");
  await app.waitFor("text:/^Step 1: the next part/", { timeout: 20_000 });
  await app.press("role:button[Stop]");
  await app.waitFor("You stopped the agent", { timeout: 20_000 });
}, 90_000);

live("a turn that failed says why and can be tried again", async () => {
  const app = await chat("chat-failure");
  await app.waitFor("I will start with the tests.", { timeout: 15_000 });
  await app.press("role:button[Retry]");
  await app.waitFor("text:/^Working/", { timeout: 15_000 });
}, 90_000);

live("a chat goes back to before a message, which is a draft again", async () => {
  const app = await chat("chat-multi-turn");
  await app.waitFor("second fixture turn complete", { timeout: 15_000 });
  await app.press("role:button[Edit from here] >> nth=1");
  await app.press("role:button[Revert and keep changes]");
  await app.waitFor("second fixture turn complete", { state: "gone", timeout: 30_000 });
  await app.waitFor("first fixture turn complete");
  await app.waitUntil(() => app.value("id:message")?.includes("And a second one, please.") ?? false);
}, 90_000);
