// The composer with the real server and its replay agent: `bash scripts/server-test.sh
// src/features/composer/server.test.tsx`. A plain `nsh test` skips it.
import { expect, open, test, type OpenOptions } from "nsh/test";
import { Live } from "vanish-native";

const settings = { introSeen: true, agentsOnQuit: "stop", followUpBehavior: "queue" };
const real = (name: string, body: () => Promise<void>) => (Live.fixtures() ? test.skip(name, body) : test(name, body, 120_000));
const start = (options: OpenOptions = {}) =>
  open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: { "vanish.settings": JSON.stringify(settings) }, ...options });
type App = Awaited<ReturnType<typeof start>>;

const message = "id:message";
const stop = "role:button[Stop]";
const logFile = "label:pasted-text.txt, 86 KB";
const queued = (text: string) => `role:group[${text}]`;
const top = (app: App, selector: string) => app.layout(selector)!.y;

/** A new chat with one of the replay agent's models: Reply, Slow reply, Fail. */
async function newChat(app: App, model: string) {
  await app.waitFor(message);
  await app.keyboard.press("mod+n");
  await pickModel(app, model);
}

async function pickModel(app: App, model: string) {
  await app.waitUntil(() => app.shows("id:model"));
  await app.press("id:model");
  await app.type("label:Search models", model);
  await app.keyboard.press("enter");
  await app.waitFor(`role:button[${model}]`);
}

async function send(app: App, text: string, key = "enter") {
  await app.type(message, text);
  await app.keyboard.press(key);
}

real("a first message makes the chat and is answered; the choices stay with the chat", async () => {
  const app = await start();
  await newChat(app, "Reply");
  await app.press("role:button[Permissions: Full access]");
  await app.press("role:radio[Supervised]");
  const hello = `Hello at ${Date.now()}`;
  await send(app, hello);
  await app.waitFor(`role:header[${hello}]`);
  await app.waitFor(`You wrote: ${hello}`);
  expect(app.value(message)).toBe("");
  await app.waitUntil(() => !app.shows(stop));
  await app.waitFor("role:button[Permissions: Supervised]");
  await pickModel(app, "Slow reply");
  const again = await start({ storage: app.storage() });
  await again.press(`role:button[${hello}]`);
  await again.waitFor("role:button[Slow reply]");
  await again.waitFor("role:button[Permissions: Supervised]");
});

real("waiting messages are edited, moved, removed and sent in order", async () => {
  const app = await start();
  await newChat(app, "Slow reply");
  await send(app, "Take your time");
  await app.waitFor(stop);
  for (const text of ["queued one", "queued two", "queued three"]) {
    await send(app, text);
    await app.waitFor(queued(text));
  }
  await app.press(`${queued("queued three")} >> role:button[Move up]`);
  await app.waitUntil(() => top(app, queued("queued three")) < top(app, queued("queued two")));
  await app.press(`${queued("queued two")} >> role:button[Remove from queue]`);
  await app.waitUntil(() => !app.shows(queued("queued two")));
  await app.press(`${queued("queued one")} >> role:button[Edit]`);
  await app.waitUntil(() => app.value(message) === "queued one");
  await app.type(message, ", edited");
  await app.keyboard.press("enter");
  await app.waitFor(queued("queued one, edited"));
  // What waits stays after a stop until the user goes on.
  await app.press(stop);
  await app.press("role:button[Resume]");
  await app.waitFor("You wrote: queued one, edited", { timeout: 40_000 });
  await app.waitFor("You wrote: queued three", { timeout: 40_000 });
});

real("Stop ends the turn, and a message steers a running one", async () => {
  const app = await start();
  await newChat(app, "Slow reply");
  await send(app, "Count slowly");
  await app.waitFor(stop);
  await send(app, "Go left instead", "mod+enter");
  await app.waitUntil(() => app.value(message) === "" && !app.shows(queued("Go left instead")));
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(stop));
  expect(app.value(message)).toBe("");
});

real("files, threads and commands come from the server", async () => {
  const app = await start();
  await newChat(app, "Reply");
  await app.type(message, "@notes");
  await app.waitFor("label:notes.md");
  await app.keyboard.press("tab");
  await app.waitUntil(() => app.value(message)?.includes("docs/notes.md") === true);
  await app.clear(message);
  await app.type(message, "/");
  await app.waitFor("label:Suggestions");
});

real("a file goes up, is still there in another run and arrives with the message", async () => {
  const first = await start();
  await newChat(first, "Reply");
  await first.paste(message, { text: "a long line of a log\n".repeat(4_000) });
  await first.waitFor(logFile);
  await first.type(message, "Read this log");
  await first.waitUntil(() => JSON.stringify(first.storage()).includes("Read this log"));
  const app = await start({ storage: first.storage() });
  await app.keyboard.press("mod+n");
  await app.waitFor(logFile);
  expect(app.value(message)).toBe("Read this log");
  await app.keyboard.press("enter");
  await app.waitFor("You wrote: Read this log");
  expect(app.shows(logFile)).toBe(false);
});

real("a prompt put aside comes back in another run", async () => {
  const app = await start();
  await newChat(app, "Reply");
  await app.type(message, "for later");
  await app.keyboard.press("mod+s");
  await app.waitUntil(() => app.value(message) === "");
  await app.waitFor("role:button[Stash, 1 prompt]");
  const again = await start({ storage: app.storage() });
  await again.waitFor("role:button[Stash, 1 prompt]");
  await again.press("role:button[Stash, 1 prompt]");
  await again.press("role:button[Take back: for later]");
  await again.waitUntil(() => again.value(message) === "for later");
});

real("a side chat answers beside its chat", async () => {
  const app = await start();
  await newChat(app, "Reply");
  await send(app, "The main thing");
  await app.waitFor("You wrote: The main thing");
  await app.waitUntil(() => !app.shows(stop));
  await send(app, "/side What did I ask?");
  await app.waitUntil(() => app.count(message) === 2);
  await app.waitFor("What did I ask?");
  // The answer of the replay agent, in both chats.
  await app.waitUntil(() => app.count("with bold words") === 2);
});
