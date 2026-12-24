// The composer with the real server and its replay agent, as scripts/server-test.sh starts them.
// A plain `nsh test` skips it.
import { expect, open, test, type OpenOptions } from "nsh/test";
import { Live } from "vanish-native";

const settings = { introSeen: true, agentsOnQuit: "stop", followUpBehavior: "queue" };
const real = (name: string, body: () => Promise<void>) => (Live.fixtures() ? test.skip(name, body) : test(name, body, 120_000));
const start = (options: OpenOptions = {}) =>
  open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: { "vanish.settings": JSON.stringify(settings) }, ...options });
type App = Awaited<ReturnType<typeof start>>;

const message = "id:message";
const REPLY = "Repeats the message";
const stop = "role:button[Stop]";
const allow = "role:button[Allow once]";
const longText = "a long line of a log\n".repeat(4_000);
const logFile = "label:pasted-text.txt, 82 KB";
const queued = (text: string) => `role:group[${text}]`;
const top = (app: App, selector: string) => app.layout(selector)!.y;

/** A new chat with one of the replay agent's models. */
async function newChat(app: App, model: string) {
  await app.waitFor("role:button[Good morning]");
  await app.keyboard.press("mod+n");
  // Its composer takes the place of the one on screen, later while the app still starts.
  await app.wait(1_000);
  await pickModel(app, model);
}

async function pickModel(app: App, model: string) {
  await app.waitUntil(() => app.shows("id:model"));
  await app.press("id:model");
  await app.type("label:Search models", model);
  await app.keyboard.press("enter");
  await app.waitFor(`role:button[${model}]`);
}

/** With full access the agent does not ask. */
async function supervised(app: App) {
  await app.press("role:button[Permissions: Full access]");
  await app.press("role:radio[Supervised]");
}

async function send(app: App, text: string, key = "enter") {
  await app.type(message, text);
  await app.keyboard.press(key);
}

real("a first message makes the chat and is answered; the choices stay with the chat", async () => {
  const app = await start();
  await newChat(app, REPLY);
  await supervised(app);
  const hello = `Hello at ${Date.now()}`;
  await send(app, hello);
  await app.waitFor(`role:header[${hello}]`);
  await app.waitFor(`You wrote: ${hello}`);
  expect(app.value(message)).toBe("");
  await app.waitUntil(() => !app.shows(stop));
  await app.waitFor("role:button[Permissions: Supervised]");
  await pickModel(app, "Long stream");
  const again = await start({ storage: app.storage() });
  await again.waitFor(`role:button[${hello}]`);
  await again.press(`role:button[${hello}]`);
  await again.waitFor("role:button[Long stream]");
  await again.waitFor("role:button[Permissions: Supervised]");
});

real("a chat without a project begins, and the next one begins without one too", async () => {
  const app = await start();
  await app.waitFor(message);
  await app.press("role:button[or start without a project]");
  await app.waitFor("role:header[What should we work on?]");
  await pickModel(app, REPLY);
  const hello = `Free ${Date.now()}`;
  await send(app, hello);
  await app.waitFor(`role:header[${hello}]`);
  await app.waitFor(`You wrote: ${hello}`);
  await app.type(message, "One more");
  await app.keyboard.press("mod+alt+enter");
  await app.waitFor("role:header[What should we work on?]");
});

real("waiting messages are edited, moved, removed and sent in order", async () => {
  const app = await start();
  // It runs for minutes.
  await newChat(app, "Long stream");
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
  await app.paste(message, { text: longText });
  await app.waitFor(logFile);
  await app.keyboard.press("enter");
  await app.waitFor(`${queued("queued one, edited")} >> 1 file`);
  await app.press(`${queued("queued three")} >> role:button[Move up]`);
  await app.press(stop);
  // The stopped turn goes on, and they wait for its end again.
  await app.press("role:button[Resume]");
  await app.waitFor(stop);
  expect(app.shows(queued("queued three")) && app.shows(queued("queued one, edited"))).toBe(true);
  await app.press(`${queued("queued one, edited")} >> role:button[Send now]`);
  await app.waitUntil(() => !app.shows(queued("queued one, edited")));
  await app.waitFor("queued one, edited");
});

real("Stop ends the turn, and a message steers a running one", async () => {
  const app = await start();
  await newChat(app, "Long stream");
  await send(app, "Count slowly");
  await app.waitFor(stop);
  await send(app, "Go left instead", "mod+enter");
  await app.waitUntil(() => app.value(message) === "" && !app.shows(queued("Go left instead")));
  await send(app, "and later this");
  await app.waitFor(queued("and later this"));
  await app.keyboard.press("escape");
  // What waits stays after a stop until the user goes on.
  await app.waitFor("role:button[Resume]");
  expect(app.shows(queued("and later this"))).toBe(true);
  expect(app.value(message)).toBe("");
});

real("an approval is answered with one key, and what was typed stays", async () => {
  const app = await start();
  await newChat(app, "Write approval");
  await supervised(app);
  await send(app, "Write the file");
  await app.waitFor(allow);
  await app.type(message, "and then");
  // For a moment after the last key a digit answers nothing.
  await app.wait(1_600);
  await app.keyboard.press("alt+1");
  await app.waitFor("Created the requested probe file.");
  await app.waitUntil(() => !app.shows(allow) && !app.shows(stop));
  expect(app.value(message)).toBe("and then");
});

real("a question is answered and the agent goes on", async () => {
  const app = await start();
  await newChat(app, "Question");
  await send(app, "Ask me something");
  await app.waitFor("Should this fixture prefer strict schemas or UI flexibility?");
  await app.wait(1_600);
  await app.press("UI flexibility");
  await app.waitFor("plan questions fixture complete");
  await app.waitUntil(() => !app.shows("id:request") && !app.shows(stop));
});

real("one prompt goes to two models, each in a worktree of its own", async () => {
  const app = await start();
  await newChat(app, REPLY);
  await app.press("id:model");
  await app.type("label:Search models", "Command output");
  await app.keyboard.press("shift+enter");
  await app.waitFor("2 models");
  await app.keyboard.press("escape");
  await app.waitFor("New worktree for each model");
  const words = `Twice ${Date.now()}`;
  await send(app, words);
  await app.waitFor("Started 2 chats in background");
  expect(app.value(message)).toBe("");
  // Two worktrees are made first.
  await app.waitFor(`role:button[${words}] >> nth=1`, { timeout: 30_000 });
  for (const at of [0, 1]) {
    await app.press(`role:button[${words}] >> nth=${at}`);
    await app.waitFor("Worktree ready");
  }
});

real("files, threads and commands come from the server", async () => {
  const app = await start();
  await newChat(app, REPLY);
  await app.type(message, "@math");
  await app.waitFor("label:math.ts");
  await app.keyboard.press("tab");
  await app.waitUntil(() => app.value(message)?.includes("src/math.ts") === true);
  await app.clear(message);
  await app.type(message, "/");
  await app.waitFor("label:Suggestions");
});

real("a file goes up, is still there in another run and arrives with the message", async () => {
  const first = await start();
  await newChat(first, REPLY);
  await first.paste(message, { text: longText });
  await first.waitFor(logFile);
  await first.press("label:Read pasted-text.txt");
  await first.waitUntil(() => first.value("label:Text of pasted-text.txt")?.startsWith("a long line") === true);
  await first.keyboard.press("escape");
  await first.type(message, "Read this log");
  await first.waitUntil(() => JSON.stringify(first.storage()).includes("Read this log"));
  const app = await start({ storage: first.storage() });
  await app.waitFor(logFile);
  expect(app.value(message)).toBe("Read this log");
  await app.keyboard.press("enter");
  await app.waitFor("You wrote: Read this log");
  expect(app.shows(logFile)).toBe(false);
});

real("a prompt put aside comes back in another run", async () => {
  const app = await start();
  await newChat(app, REPLY);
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
  await newChat(app, REPLY);
  await send(app, "The main thing");
  await app.waitFor("You wrote: The main thing");
  await app.waitUntil(() => !app.shows(stop));
  await send(app, "/side What did I ask?");
  await app.waitUntil(() => app.count(message) === 2);
  await app.waitFor("What did I ask?");
  // The replay agent repeats what it was sent: here the conversation so far.
  await app.waitUntil(() => app.texts().some((text) => text.startsWith("You wrote: Context handoff")));
});
