// The chat on a real server that answers with the replay agent. It needs VANISH_SERVER and
// the chats "chat-command-output", "chat-bench-stream" and "chat-failure", each
// named after the scene it plays and at rest; a plain `nsh test` skips it.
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
  await app.waitFor("text:Settled", { timeout: 15_000 });
  // Chats that work may stand in a folded group.
  if (!app.shows(`role:button[${title}]`)) await app.press("text:Working");
  await app.waitFor(`role:button[${title}]`, { timeout: 15_000 });
  await app.press(`role:button[${title}]`);
  await app.waitFor(`role:header[${title}]`);
  // Nothing is sent before the chat is there.
  await app.waitUntil(() => app.shows("No messages yet") || app.texts("label:Conversation").join("") !== "", { timeout: 15_000 });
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
  const text = `Hello ${Date.now() % 100_000}`;
  await send(app, text);
  await app.waitFor(text, { timeout: 15_000 });
  await app.waitUntil(() => app.texts("label:Conversation").join("").split(text)[1]?.includes("Worked for") ?? false, { timeout: 20_000 });
  await app.waitFor("label:Conversation >> text:/^Working/", { state: "gone", timeout: 20_000 });
}, 90_000);

live("a long answer grows, and Stop ends it", async () => {
  const app = await chat("chat-bench-stream");
  const after = (text: string, words: string) =>
    app.waitUntil(() => app.texts("label:Conversation").join("").split(text)[1]?.includes(words) ?? false, { timeout: 20_000 });
  const first = `Take your time ${Date.now() % 100_000}`;
  await send(app, first);
  await after(first, "Step 1: the next part");
  await after(first, "Step 2: the next part");
  await app.press("role:button[Stop]");
  await after(first, "Stopped by user");
  // The stopped turn keeps all its rows until the next one starts, then it folds.
  const second = `Go on ${Date.now() % 100_000}`;
  await send(app, second);
  await after(first, "You stopped after");
  await after(second, "Step 1: the next part");
  await app.press("role:button[Stop]");
  await after(second, "Stopped by user");
}, 90_000);

live("a turn that failed says why", async () => {
  const app = await chat("chat-failure");
  const text = `Try ${Date.now() % 100_000}`;
  await send(app, text);
  await app.waitFor(text, { timeout: 15_000 });
  await app.waitFor("label:Conversation >> text:/^Working/", { timeout: 15_000 });
  await app.waitFor("label:Conversation >> text:/^Working/", { state: "gone", timeout: 20_000 });
  await app.waitFor("label:Conversation >> Provider turn failed.");
}, 90_000);

live("a reply says which answer it is to", async () => {
  const app = await chat("chat-command-output");
  await app.press(`role:button[Reply to this response] >> nth=${app.count("role:button[Reply to this response]") - 1}`);
  const text = `Why ${Date.now() % 100_000}`;
  await send(app, text);
  // The chip of the reply stands before it.
  await app.waitFor(`label:Conversation >> text:/${text}$/`, { timeout: 15_000 });
  await app.waitFor("label:Conversation >> text:/^Working/", { timeout: 15_000 });
  await app.waitFor("label:Conversation >> text:/^Working/", { state: "gone", timeout: 20_000 });
  await app.waitFor("label:Go to the response this replies to: The command printed one JSON line.");
}, 90_000);

live("a chat goes back to before a message, which is a draft again", async () => {
  const app = await chat("chat-command-output");
  const text = `Take ${Date.now() % 100_000} back`;
  await send(app, text);
  await app.waitFor(`label:Conversation >> text:${text}`, { timeout: 15_000 });
  await app.waitFor("label:Conversation >> text:/^Working/", { timeout: 15_000 });
  await app.waitFor("label:Conversation >> text:/^Working/", { state: "gone", timeout: 20_000 });
  await app.waitUntil(() => app.value("id:message") === "");
  await app.press(`role:button[Edit from here] >> nth=${app.count("role:button[Edit from here]") - 1}`);
  await app.press("role:button[Revert and keep changes]");
  await app.waitFor(`label:Conversation >> text:${text}`, { state: "gone", timeout: 30_000 });
  await app.waitUntil(() => app.value("id:message") === text);
}, 90_000);
