import { expect, open, test, type App } from "nsh/test";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true, threadPanelOpen: false }), "vanish.sidebar": JSON.stringify({ settledOpen: true }) };

/** The app with one of the invented chats of `samples` open. */
async function chat(title: string) {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: settled });
  await app.waitFor(title);
  await app.press(`role:button[${title}]`);
  await app.waitFor(`role:header[${title}]`);
  return app;
}
/** Goes down from the start of the conversation until it is there. */
async function find(app: App, selector: string) {
  await app.wheel("label:Conversation", { y: -6000 });
  for (let tries = 0; tries < 10 && !app.shows(selector); tries++) await app.wheel("label:Conversation", { y: 300 });
}
const finished = "Refactor the event queue";
const long = "Write the setup guide";

test("a long chat opens at its end and follows it again after a way up", async () => {
  const app = await chat(long);
  await app.waitFor("Go on with part 698.");
  expect(app.shows("role:button[Scroll to end]")).toBe(false);
  await app.wheel("label:Conversation", { y: -900 });
  await app.waitFor("role:button[Scroll to end]");
  await app.press("role:button[Scroll to end]");
  await app.waitFor("role:button[Scroll to end]", { state: "gone" });
  await app.waitFor("Go on with part 698.");
});

test("a chat opens again where the reader left it", async () => {
  const app = await chat(long);
  await app.wheel("label:Conversation", { y: -3000 });
  await app.waitFor("role:button[Scroll to end]");
  const top = app.layout("label:Conversation")!.y;
  const seen = app.texts("text:/^Go on with part \\d+/").find((text) => app.layout(`text:${text}`)!.y > top)!;
  const before = app.layout(`text:${seen}`)!.y;
  await app.press(`role:button[${finished}]`);
  await app.waitFor("Now use it in the volume slider.");
  await app.press(`role:button[${long}]`);
  await app.waitFor(`text:${seen}`);
  // It is transparent until its rows are measured and it stands there.
  await app.waitUntil(() => Math.abs(app.layout(`text:${seen}`)!.y - before) < 2);
});

test("a finished turn opens under its header, which stays where it is", async () => {
  const app = await chat(finished);
  const header = "role:button[Worked for 1m 4s]";
  await app.waitFor(header);
  const before = app.layout(header)!.y;
  await app.press(header);
  await app.waitFor("The slider clamps by hand in two places. I replace both.");
  expect(Math.abs(app.layout(header)!.y - before) < 2).toBe(true);
  await app.press(header);
  await app.waitFor("The slider clamps by hand in two places. I replace both.", { state: "gone" });
});

test("a command shows its output and its exit code", async () => {
  const app = await chat(finished);
  await app.press("role:button[Worked for 1m 4s]");
  // The stand-in shows each line of work by itself.
  const group = "role:button[/^Changed 1 file and ran 1 command/]";
  if (app.shows(group)) await app.press(group);
  await app.press("role:button[/^(Ran )?bun test/]");
  await app.waitFor("exit 1");
  await app.waitFor("text:/expected 100, got 101/");
});

test("a change of one file names the file and not what was done", async () => {
  const app = await chat(finished);
  await app.press("role:button[Worked for 1m 4s]");
  const words = () => app.texts().filter((text) => text === "edit").length;
  const before = words();
  await app.press("role:button[/^Edited /]");
  await app.waitFor("role:button[Open diff]");
  expect(words()).toBe(before);
});

test("find goes from match to match and opens what hides one", async () => {
  const app = await chat(finished);
  await app.keyboard.press("mod+f");
  await app.type("role:search[Find in thread]", "slider");
  await app.waitFor("1/2");
  await app.submit("role:search[Find in thread]");
  await app.waitFor("2/2");
  await app.waitFor("The slider clamps by hand in two places. I replace both.");
  await app.type("role:search[Find in thread]", "zzz");
  await app.waitFor("0/0");
  await app.keyboard.press("escape");
  await app.waitFor("role:search[Find in thread]", { state: "gone" });
});

test("going back to a message asks first, and says why it failed", async () => {
  const app = await chat(finished);
  await app.press("label:Edit from here >> nth=1");
  await app.waitFor("Edit from here?");
  await app.press("role:button[Revert and keep changes]");
  await app.waitFor("Not connected to a server.");
  await app.waitFor("role:button[Worked for 1m 4s]");
});

test("an answer is copied as it was written", async () => {
  const app = await chat(finished);
  await app.press("label:Copy message >> nth=3");
  await app.waitUntil(() => app.clipboard()?.startsWith("One test expected the old upper limit") ?? false);
});

test("a failed turn says what happened", async () => {
  const app = await chat("Add rate limits to the public routes");
  await app.waitFor("Usage limit reached.");
  // A subagent that failed stands under the closed turn, as its own row.
  await find(app, "The page does not exist.");
  await app.waitFor("Update the docs");
  await app.waitFor("The page does not exist.");
  expect(app.shows("Review the public API")).toBe(false);
});

test("a chat that the agent started says how it stands", async () => {
  const app = await chat("Add rate limits to the public routes");
  await find(app, "role:button[Open chat]");
  await app.waitFor("id:chat-rows >> Done");
});

test("the turn before is one step away", async () => {
  const app = await chat(long);
  await app.waitFor("Go on with part 698.");
  await app.press("role:button[Previous turn]");
  await app.waitFor("role:button[Scroll to end]");
  await app.press("role:button[Next turn]");
  await app.waitFor("role:button[Scroll to end]", { state: "gone" });
  await app.waitFor("Go on with part 698.");
});

test("a chat without messages says what to do", async () => {
  const app = await chat("Ideas for the release notes");
  await app.waitFor("No messages yet");
});

test("the page keys turn the chat while a message is written", async () => {
  const app = await chat(long);
  await app.waitFor("Go on with part 698.");
  await app.type("id:message", "");
  await app.keyboard.press("pageup");
  await app.waitFor("role:button[Scroll to end]");
  await app.keyboard.press("pagedown");
  await app.waitFor("role:button[Scroll to end]", { state: "gone" });
  await app.keyboard.press("home");
  await app.waitFor("Go on with part 1.");
  await app.keyboard.press("end");
  await app.waitFor("Go on with part 698.");
});

test("a chat opens at the last message when the settings say so", async () => {
  const app = await open("../../../App.tsx", { platform: "windows", width: 1280, height: 480, storage: { "vanish.settings": JSON.stringify({ introSeen: true, threadPanelOpen: false, openThreadsAtLastUserMessage: true }) } });
  await app.waitFor("Seed the database with sample orchards");
  await app.press("role:button[Write the setup guide]");
  const last = "text:/^Why does message 699 wait/";
  await app.waitFor(last);
  expect(app.layout(last)!.y - app.layout("label:Conversation")!.y < 60).toBe(true);
});

test("files and what was attached are chips in the text", async () => {
  const app = await chat("Add rate limits to the public routes");
  const excerpt = "role:button[Terminal excerpt, Terminal 1 lines 3 to 5. Show details]";
  await find(app, excerpt);
  await app.press(excerpt);
  await app.waitFor("Lines 3–5");
  await app.keyboard.press("escape");
  await app.waitFor("Lines 3–5", { state: "gone" });
  expect(app.shows("label:Unavailable context, an old excerpt")).toBe(true);
  await app.press("role:link[Open queue.rs]");
  await app.waitFor("role:tab[queue.rs]");
});

test("a picture opens large and closes again", async () => {
  const app = await chat("Add rate limits to the public routes");
  await app.wheel("label:Conversation", { y: -6000 });
  await app.press("role:button[Preview Load of the worker]");
  await app.waitFor("role:button[Load of the worker, zoomable image]");
  await app.keyboard.press("escape");
  await app.waitFor("role:button[Load of the worker, zoomable image]", { state: "gone" });
});

test("find shows a match in turns that are not loaded yet", async () => {
  const app = await chat(long);
  await app.waitFor("Go on with part 698.");
  await app.keyboard.press("mod+f");
  await app.type("role:search[Find in thread]", "part 1.");
  await app.waitFor("1/1");
  await app.waitFor("Go on with part 1.");
});
