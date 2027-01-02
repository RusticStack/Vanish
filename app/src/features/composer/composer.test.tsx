import { expect, open, test, type OpenOptions } from "nsh/test";
import type { FixtureChange } from "./fixture";
import { changedRange, chipOf, chipSpansOf, styledOf } from "./logic";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) =>
  open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: settled, host: {}, ...options });
type App = Awaited<ReturnType<typeof start>>;

const message = "id:message";
const text = (app: App) => app.value(message);

async function openChat(app: App, title: string) {
  await app.waitFor(`role:button[${title}]`);
  await app.press(`role:button[${title}]`);
  await app.waitFor(message);
}

async function returnFromFork(app: App) {
  await app.waitFor("role:header[Write the setup guide]");
  // Two quick presses on the same sidebar row start renaming the chat.
  await app.press("label:Go back");
  await app.waitFor("role:header[Refactor the event queue]");
  await app.waitFor(message);
}

/** The commands that went out, in order. */
const sent = (app: App): { command: string; value: any }[] => JSON.parse(app.storage()["fixture.composer.sent"] ?? "[]");
const sentOf = (app: App, command: string) => sent(app).filter((entry) => entry.command === command).map((entry) => entry.value);
const change = (app: App, what: FixtureChange) => app.host.send("composer", what);

test("releasing an idle session keeps the chat and unsent follow-up", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "Keep this draft");
  const agent = {
    title: "Finished", detail: "Session idle", tone: "finished" as const,
    explanation: "Workstation · The provider is ready for a follow-up and can still use memory.",
    releaseAfterRun: "reply-4",
  };
  await change(app, { thread: "queue", set: { agent } });
  const details = "label:Finished · Session idle. Agent session details";
  await app.press(details);
  await app.waitFor("role:button[Release session]");
  await app.keyboard.press("escape");
  await app.waitFor("role:button[Release session]", { state: "gone" });
  await app.press(details);
  await app.press("role:button[Release session]");
  await app.waitFor("label:Finished · Session released. Agent session details");
  expect(sentOf(app, "releaseSession")).toEqual(["reply-4"]);
  expect(text(app)).toBe("Keep this draft");
  await app.press("label:Finished · Session released. Agent session details");
  expect(app.shows("role:button[Release session]")).toBe(false);
});

test("what is typed stays with its chat and outlives the app", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "half a thought");
  await openChat(app, "Seed the database with sample orchards");
  expect(text(app)).toBe("");
  await openChat(app, "Refactor the event queue");
  expect(text(app)).toBe("half a thought");
  await app.waitUntil(() => JSON.stringify(app.storage()).includes("half a thought"));
  const again = await start({ storage: app.storage() });
  await openChat(again, "Refactor the event queue");
  await again.waitUntil(() => text(again) === "half a thought");
});

test("a message left on its way is back on first open, with what was typed after it", async () => {
  const app = await start({ storage: { ...settled, "vanish.draft.sending/local/queue": "on its way", "vanish.draft.local/queue": "later" } });
  await openChat(app, "Refactor the event queue");
  await app.waitUntil(() => text(app) === "on its way\n\nlater");
  await app.waitUntil(() => !app.storage()["vanish.draft.sending/local/queue"]);
  expect(app.storage()["vanish.draft.local/queue"]).toBe("on its way\n\nlater");
});

test("Enter sends once, and a message that fails is back in the field with its original id", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "first");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "send").length === 1);
  expect(sentOf(app, "send")[0].text).toBe("first");
  expect(text(app)).toBe("");
  await change(app, { thread: "queue", fail: "The server is out of space." });
  await app.type(message, "second");
  await app.keyboard.press("enter");
  await app.waitFor("The server is out of space.");
  expect(text(app)).toBe("second");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "send").length === 3);
  expect(sentOf(app, "send")[2].id).toBe(sentOf(app, "send")[1].id);
});

test("discard retires a lost receipt and Undo preserves the original attempt", async () => {
  for (const [undo, fresh] of [[false, false], [false, true], [true, true]] as const) {
    const app = await start();
    await openChat(app, "Refactor the event queue");
    await change(app, { thread: "queue", fail: "Receipt lost" });
    if (fresh) {
      await app.type(message, "/clear");
      await app.keyboard.press("enter");
      await app.waitFor("Your next message starts a fresh session");
    }
    await app.type(message, "same text");
    await app.keyboard.press("enter");
    await app.waitFor("Receipt lost");
    await openChat(app, "Seed the database with sample orchards");
    await app.hover("role:button[Refactor the event queue]");
    await app.press("label:Discard draft");
    await app.waitFor("role:button[Undo]");
    if (undo) await app.press("role:button[Undo]");
    await openChat(app, "Refactor the event queue");
    await app.waitUntil(() => text(app) === (undo ? "same text" : ""));
    if (!undo) await app.type(message, "same text");
    await app.press("Send");
    await app.waitUntil(() => sentOf(app, "send").length === 2);
    const [first, second] = sentOf(app, "send");
    expect(first.id === second.id).toBe(undo);
    expect(second.freshContext).toBe(undo && fresh);
  }
});

test("a blank draft keeps its hidden terminal when another draft is opened", async () => {
  const app = await start();
  await app.waitFor(message);
  await app.type(message, "earlier draft");
  await app.keyboard.press("mod+shift+n");
  await app.waitUntil(() => text(app) === "");
  await app.keyboard.press("ctrl+j");
  await app.waitFor("label:Terminal 1");
  await app.type("label:Terminal 1", "echo kept-terminal");
  await app.keyboard.press("enter");
  await app.waitFor("kept-terminal");
  await app.keyboard.press("ctrl+j");
  await app.waitFor("role:region[Terminal drawer]", { state: "gone" });
  await app.press("role:button[Draft: earlier draft]");
  await app.waitUntil(() => text(app) === "earlier draft");
  await app.press("role:button[Draft: Tabs and terminals]");
  await app.waitUntil(() => text(app) === "");
  await app.keyboard.press("ctrl+j");
  await app.waitFor("kept-terminal");
});

test("Shift and Enter makes a line and goes on with a list", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "- one");
  await app.keyboard.press("shift+enter");
  await app.type(message, "two");
  expect(text(app)).toBe("- one\n- two");
  await app.keyboard.press("shift+enter");
  await app.keyboard.press("shift+enter");
  expect(text(app)).toBe("- one\n- two\n");
  expect(sentOf(app, "send").length).toBe(0);
});

test("with Control and Enter to send, Enter alone makes a line", async () => {
  const app = await start({ storage: { "vanish.settings": JSON.stringify({ introSeen: true, sendShortcut: "mod-enter" }) } });
  await openChat(app, "Refactor the event queue");
  await app.type(message, "one");
  await app.keyboard.press("enter");
  await app.type(message, "two");
  expect(text(app)).toBe("one\ntwo");
  expect(sentOf(app, "send").length).toBe(0);
  await app.keyboard.press("mod+enter");
  await app.waitUntil(() => sentOf(app, "send").length === 1);
  expect(sentOf(app, "send")[0].text).toBe("one\ntwo");
});

test("Tab takes the suggested message, Escape puts it away, and nothing is sent", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await change(app, { thread: "queue", set: { nextPrompt: "Run the tests" } });
  await app.waitFor("role:button[Use the suggested message]");
  await app.keyboard.press("tab");
  expect(text(app)).toBe("Run the tests");
  await app.keyboard.press("mod+a");
  await app.keyboard.press("backspace");
  await app.waitFor("role:button[Use the suggested message]");
  await app.keyboard.press("escape");
  await app.waitFor("role:button[Use the suggested message]", { state: "gone" });
  expect(text(app)).toBe("");
  expect(sentOf(app, "send").length).toBe(0);
});

test("a digit is text in the field, and answers a request outside it", async () => {
  const app = await start();
  await openChat(app, "Add rate limits to the public routes");
  await app.waitFor("id:request");
  await app.type(message, "1 more thing");
  expect(sentOf(app, "decide").length).toBe(0);
  await app.wait(500);
  await app.keyboard.press("alt+1");
  await app.waitUntil(() => sentOf(app, "decide").length === 1);
  expect(sentOf(app, "decide")[0].value.decision).toBe("accept");
  expect(text(app)).toBe("1 more thing");
});

test("a key pressed twice answers one request, not the next", async () => {
  const app = await start();
  await openChat(app, "Add rate limits to the public routes");
  await app.waitFor("1 of 2 waiting");
  await app.wait(500);
  await app.keyboard.press("1");
  await app.keyboard.press("1");
  await app.wait(100);
  expect(sentOf(app, "decide").map((entry) => entry.request)).toEqual(["ask-command"]);
});

test("an answer that fails can be given again", async () => {
  const app = await start();
  await openChat(app, "Add rate limits to the public routes");
  await app.waitFor("id:request");
  await change(app, { thread: "limits", fail: "The request is gone." });
  await app.wait(500);
  await app.keyboard.press("1");
  await app.waitUntil(() => sentOf(app, "decide").length === 1);
  await app.waitFor("The request is gone.");
});

test("a request that arrives while typing waits for a pause", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "write");
  await change(app, { thread: "queue", ask: "command" });
  expect(app.shows("id:request")).toBe(false);
  await app.type(message, " 1");
  await app.waitFor("id:request", { timeout: 4000 });
  expect(text(app)).toBe("write 1");
  expect(sentOf(app, "decide").length).toBe(0);
});

test("a question takes a choice by key and a typed answer, and the draft comes back", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "my draft");
  await app.wait(1600);
  await change(app, { thread: "queue", ask: "question" });
  await app.waitFor("id:request");
  expect(text(app)).toBe("");
  await app.wait(500);
  await app.keyboard.press("alt+1");
  await app.waitFor("2/2");
  await app.type(message, "all of them");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "answer").length === 1);
  await app.waitUntil(() => text(app) === "my draft");
});

test("a question that wants two choices says so and waits for the second", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await change(app, { thread: "queue", ask: "question" });
  await app.waitFor("id:request");
  await app.press("role:radio[On this device]");
  await app.waitFor("Choose at least 2");
  await app.press("role:checkbox[Narrow]");
  expect(app.accessibility("role:button[Submit answers]")?.disabled).toBe(true);
  await app.press("role:checkbox[Wide]");
  await app.press("role:button[Submit answers]");
  await app.waitUntil(() => sentOf(app, "answer").length === 1);
});

test("a file alone answers a question and leaves the draft's files", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.dropFiles("id:composer", ["file:///C:/work/shot.png"]);
  await app.waitFor("shot.png");
  await app.wait(1600);
  await change(app, { thread: "queue", ask: "question" });
  await app.waitFor("id:request");
  await app.wait(500);
  await app.keyboard.press("alt+1");
  await app.waitFor("2/2");
  expect(app.count("label:Remove shot.png")).toBe(0);
  await app.dropFiles("id:composer", ["file:///C:/work/sizes.csv"]);
  await app.waitFor("sizes.csv");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "answer").length === 1);
  expect(Object.values(sentOf(app, "answer")[0].value.files)).toEqual([["sizes.csv"]]);
  await app.waitFor("shot.png");
});

test("while the agent runs Enter steers, Control and Enter queues", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  await app.type(message, "look at the log");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "send").length === 1);
  await app.type(message, "then tidy up");
  await app.keyboard.press("ctrl+enter");
  await app.waitUntil(() => sentOf(app, "send").length === 2);
  expect(sentOf(app, "send").map((value) => value.delivery)).toEqual(["steer", "queue"]);
});

test("the fork suggestion keeps the remaining draft on refusal and success", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  const original = " Leave my draft here";
  await app.type(message, original);
  const choose = async () => {
    await app.keyboard.press("ctrl+home");
    for (const key of ["/", "f", "o", "r", "k"]) await app.keyboard.press(key);
    await app.waitFor("role:option[/fork]");
    expect(text(app)).toBe("/fork" + original);
    await app.press("role:option[/fork]");
  };
  await change(app, { thread: "queue", fail: "Fork failed for this chat." });
  await choose();
  await app.waitFor("Fork failed for this chat.");
  expect(text(app)).toBe(original);
  await choose();
  await returnFromFork(app);
  expect(text(app)).toBe(original);
});

test("reopening an unfinished queued edit restores exactly one copy", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  await app.press("id:queue >> label:Edit >> nth=0");
  const original = "Then run the whole suite twice";
  const updated = original + " at noon";
  await app.waitUntil(() => text(app) === original);
  await app.type(message, " at noon");
  await app.waitUntil(() => Object.entries(app.storage()).some(([key, value]) => key.startsWith("vanish.draft.edit/") && value === updated));
  const again = await start({ storage: app.storage() });
  await openChat(again, "Fix the flaky upload test");
  await again.press("id:queue >> label:Edit >> nth=0");
  await again.waitFor("Editing a waiting message");
  await again.waitUntil(() => (text(again) ?? "").includes("at noon"));
  await again.press("label:Save the waiting message");
  await again.waitUntil(() => sentOf(again, "editQueued").length === 1);
  expect(sentOf(again, "editQueued")[0].text).toBe(updated);
});

test("a standalone fork clears its own command only after success", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await change(app, { thread: "queue", fail: "The fork was refused" });
  await app.type(message, "/fork");
  await app.keyboard.press("escape");
  await app.keyboard.press("enter");
  await app.waitFor("The fork was refused");
  expect(text(app)).toBe("/fork");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "fork").length === 2);
  await returnFromFork(app);
  expect(text(app)).toBe("");
});

test("a late fork reply leaves the new draft alone", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await change(app, { thread: "queue", holdReply: true });
  await app.type(message, "/fork");
  await app.keyboard.press("escape");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "fork").length === 1);
  await app.clear(message);
  await app.type(message, "Keep this in the first chat");
  await change(app, { thread: "queue", holdReply: false });
  await returnFromFork(app);
  expect(text(app)).toBe("Keep this in the first chat");
});

test("an empty edit with an attachment survives a restart and Cancel resets it", async () => {
  const original = "Check the log";
  const edit = async (app: App) => {
    await openChat(app, "Fix the flaky upload test");
    await change(app, { thread: "flaky", set: { queue: [{
      runId: "q3", text: original, from: null, automation: null, held: null, saving: false, runtimeMode: null, interactionMode: null,
      attachments: [{ id: "log", name: "test.log", kind: "file", sizeBytes: 30, preview: null, text: true, state: "ready", progress: null, problem: null }],
    }] } });
    await app.press("id:queue >> label:Edit >> nth=0");
    await app.waitFor("label:Remove test.log");
  };
  const app = await start();
  await edit(app);
  await app.waitUntil(() => text(app) === original);
  await app.clear(message);
  await app.waitUntil(() => Object.entries(app.storage()).some(([key, value]) => key.startsWith("vanish.draft.edit/") && value === ""));
  const again = await start({ storage: app.storage() });
  await edit(again);
  expect(text(again)).toBe("");
  await again.press("Cancel");
  await again.waitUntil(() => sentOf(again, "closeQueued").length === 1);
  await again.press("id:queue >> label:Edit >> nth=0");
  await again.waitUntil(() => text(again) === original);
});

test("a waiting message is edited in the field and the draft is kept", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  await app.type(message, "draft");
  await app.press("id:queue >> label:Edit >> nth=0");
  await app.waitUntil(() => text(app) === "Then run the whole suite twice");
  await app.type(message, " more");
  await app.dropFiles("id:composer", ["file:///C:/work/run.log"]);
  await app.waitFor("run.log");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "editQueued").length === 1);
  expect(sentOf(app, "editQueued")[0].text).toBe("Then run the whole suite twice more");
  expect(sentOf(app, "editQueued")[0].files).toEqual(["run.log"]);
  await app.waitUntil(() => text(app) === "draft");
  expect(app.count("label:Remove run.log")).toBe(0);
});

test("saving a queued edit leaves newer typing and its attachments in the field", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  await app.press("id:queue >> label:Edit >> nth=0");
  await app.waitFor("Editing a waiting message");
  await app.dropFiles("id:composer", ["file:///C:/work/queue.log"]);
  await app.waitFor("queue.log");
  await change(app, { thread: "flaky", holdReply: true });
  await app.press("label:Save the waiting message");
  await app.waitUntil(() => sentOf(app, "editQueued").length === 1);
  expect(sentOf(app, "editQueued")[0].text).toBe("Then run the whole suite twice");
  expect(sentOf(app, "editQueued")[0].files).toEqual(["queue.log"]);
  await app.type(message, " after lunch");
  await change(app, { thread: "flaky", holdReply: false });
  await app.waitFor("Your newer edits are still in the field");
  expect(text(app)).toBe("Then run the whole suite twice after lunch");
  expect(sentOf(app, "closeQueued")).toEqual([]);
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "closeQueued").length === 1);
  expect(sentOf(app, "editQueued")[1].text).toBe("Then run the whole suite twice after lunch");
  expect(sentOf(app, "editQueued")[1].files).toEqual(["queue.log"]);
});

test("removing a file while a queued edit saves keeps the removal for the next save", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  await app.press("id:queue >> label:Edit >> nth=0");
  await app.waitFor("Editing a waiting message");
  await app.dropFiles("id:composer", ["file:///C:/work/queue.log"]);
  await app.waitFor("label:Remove queue.log");
  await change(app, { thread: "flaky", holdReply: true });
  await app.press("label:Save the waiting message");
  await app.waitUntil(() => sentOf(app, "editQueued").length === 1);
  await app.press("label:Remove queue.log");
  await change(app, { thread: "flaky", holdReply: false });
  await app.waitFor("Your newer edits are still in the field");
  expect(sentOf(app, "closeQueued")).toEqual([]);
  await app.press("label:Save the waiting message");
  await app.waitUntil(() => sentOf(app, "closeQueued").length === 1);
  expect(sentOf(app, "editQueued").map((edit) => edit.files)).toEqual([["queue.log"], []]);
});

test("a waiting message tells its own mode and permissions, and is edited with them", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  const waits = { runId: "q3", text: "Look for a cause first", attachments: [], from: null, automation: null, held: null, saving: false };
  await change(app, { thread: "flaky", set: { queue: [{ ...waits, runtimeMode: "approval-required", interactionMode: "plan" }], runtimeMode: "auto" } });
  await app.waitFor("Plan · Supervised");
  await app.waitFor("label:Mode: build");
  await app.press("id:queue >> label:Edit");
  await app.press("label:Mode: plan");
  await app.press("role:button[Permissions: Supervised]");
  // More than the chat is allowed is not for one of its messages.
  await app.waitFor("Give the chat these permissions first.");
  await app.press("role:radio[Auto-accept edits]");
  await app.waitUntil(() => !app.shows("role:radio[Supervised]"));
  await app.type(message, " today");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "editQueued").length === 1);
  expect(sentOf(app, "editQueued")[0].modes).toEqual({ runtimeMode: "auto-accept-edits", interactionMode: "default" });
  // The chat stays as it was.
  await app.waitFor("role:button[Permissions: Auto]");
  expect(sent(app).filter(({ command }) => command.startsWith("set"))).toEqual([]);
});

test("a waiting message put aside leaves the queue", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  await app.type(message, "draft");
  await app.press("id:queue >> label:Edit >> nth=0");
  await app.waitUntil(() => text(app) === "Then run the whole suite twice");
  await app.keyboard.press("ctrl+s");
  await app.waitUntil(() => sentOf(app, "removeQueued").length === 1);
  expect(sentOf(app, "stash")).toEqual(["Then run the whole suite twice"]);
  await app.waitUntil(() => text(app) === "draft");
  // Before that it would go out as it was.
  await app.waitUntil(() => sentOf(app, "closeQueued").length === 1);
  const commands = sent(app).map(({ command }) => command);
  expect(commands.indexOf("closeQueued")).toBeGreaterThan(commands.indexOf("removeQueued"));
});

test("a waiting message may go out once its edit is given up or came too late", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  await app.press("id:queue >> label:Edit >> nth=0");
  await app.waitFor("Editing a waiting message");
  expect(sentOf(app, "closeQueued")).toEqual([]);
  await app.press("Cancel");
  await app.waitUntil(() => sentOf(app, "closeQueued").length === 1);
  await app.press("id:queue >> label:Edit >> nth=0");
  await app.waitFor("Editing a waiting message");
  await change(app, { thread: "flaky", set: { queue: [] } });
  await app.waitFor("The message is no longer waiting");
  await app.waitUntil(() => sentOf(app, "closeQueued").length === 2);
});

test("Escape stops the agent only when nothing is typed", async () => {
  const app = await start();
  await openChat(app, "Fix the flaky upload test");
  await app.type(message, "x");
  await app.keyboard.press("escape");
  expect(sentOf(app, "stop").length).toBe(0);
  await app.keyboard.press("backspace");
  await app.keyboard.press("escape");
  await app.waitUntil(() => sentOf(app, "stop").length === 1);
});

test("the list after @ inserts a file and gives the keys back", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "see @work");
  await app.waitFor("id:suggestions");
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.shows("id:suggestions"));
  expect(text(app)).toContain("worker.ts");
  expect(sentOf(app, "send").length).toBe(0);
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "send").length === 1);
});

test("the Markdown budget ends between complete marks, including on one dense line", async () => {
  for (const token of ["`x` ", "`x`\n", "**x** ", "~~x~~ ", "_x_ "]) {
    const spans = styledOf(token.repeat(5_000), 0, Infinity);
    expect(spans.length).toBe(498);
    expect(spans.every(({ kind }, index) => (kind === "mark") === (index % 3 !== 1))).toBe(true);
  }
  const dense = "`x` ".repeat(166);
  expect(styledOf("# Title\n" + dense, 0, Infinity).length).toBe(500);
  expect(styledOf("- item\n" + dense + "\n> quote", 0, Infinity).length).toBe(499);
});

test("code, escaped labels and citations retain the editor's UTF-16 columns", async () => {
  const text = "🧭 **太陽** `*x*` _𝛃_ ~~no~~\n- [x] [A\\]𝛃](./x) $build model:x/abc\n~~~ts\n**ignored**\n~~~~";
  const words = styledOf(text, 0, Infinity).filter(({ kind }) => kind !== "mark");
  expect(words.map(({ line, start, end, kind }) => [line, start, end, kind])).toEqual([
    [0, 11, 14, "code"], [0, 5, 7, "strong"], [0, 23, 25, "strike"], [0, 17, 19, "emphasis"], [3, 0, 11, "block"],
  ]);
  const links = text + "\n[x](vanish-citation:r?text=one+two) [bad](vanish-citation:r?text=%FF)";
  const chips = chipSpansOf(links).map((part) => chipOf(links, part));
  expect(chips.map(({ label }) => label)).toEqual(["A]𝛃", null, null, "“one two”", "bad"]);
  expect(chips[0]).toEqual({ line: 1, start: 6, end: 18, label: "A]𝛃" });
});

test("a long edit sends only the changed range and never splits an emoji", async () => {
  const before = "a".repeat(4_000);
  const after = "b".repeat(5_000);
  expect(changedRange(before, before + "!")).toEqual({ start: 4_000, end: 4_000, insert: "!" });
  expect(changedRange(before + "😃" + after, before + "😄" + after)).toEqual({ start: 4_000, end: 4_002, insert: "😄" });
  expect(changedRange(before + after, before + "\n🌑\n" + after)).toEqual({ start: 4_000, end: 4_000, insert: "\n🌑\n" });
  expect(changedRange("", "\ud800x\udcff").insert).toBe("\ufffdx\ufffd");
});

test("a pasted long draft keeps the caret at a chip and continues its list", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  const prefix = "🧭 one line\n".repeat(200) + "- note ";
  await app.paste(message, { text: prefix + "[𝛃](./x)" });
  await app.keyboard.press("backspace");
  expect(text(app)).toBe(prefix);
  await app.keyboard.press("shift+enter");
  expect(text(app)).toBe(prefix + "\n- ");
});

test("a long paste becomes a file, a short one text", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.paste(message, { text: "short" });
  expect(text(app)).toBe("short");
  await app.paste(message, { text: "long ".repeat(8000) });
  await app.waitFor("pasted-text.txt");
  await app.press("label:Read pasted-text.txt");
  await app.waitFor("label:Text of pasted-text.txt");
  expect(app.value("label:Text of pasted-text.txt")!.length).toBeGreaterThan(32_000);
  await app.keyboard.press("escape");
  await app.waitFor("label:Text of pasted-text.txt", { state: "gone" });  expect(text(app)).toBe("short");
});

test("the arrow brings back what was sent before", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.keyboard.press("up");
  await app.waitUntil(() => text(app)!.startsWith("Add `clamp`"));
  await app.keyboard.press("up");
  await app.waitUntil(() => text(app) === "What does the queue do on shutdown?");
  await app.keyboard.press("down");
  await app.keyboard.press("down");
  await app.waitUntil(() => text(app) === "");
});

test("one prompt goes to several models, and a plain press takes one again", async () => {
  const app = await start();
  await app.waitFor(message);
  await app.type(message, "Try three ways");
  await app.press("id:model");
  await app.type("label:Search models", "gpt");
  await app.keyboard.press("shift+enter");
  await app.waitFor("2 models");
  await app.keyboard.press("down");
  await app.keyboard.press("shift+enter");
  await app.waitFor("3 models");
  await app.keyboard.press("escape");
  await app.waitFor("New worktree for each model");
  await app.press("label:Send");
  await app.waitUntil(() => sentOf(app, "sendToModels").length === 1);
  const [first] = sentOf(app, "sendToModels");
  expect([first.text, first.models.length, first.workspace.mode]).toEqual(["Try three ways", 3, "worktree"]);
  await app.waitUntil(() => text(app) === "" && app.count("3 models") === 0);
});

test("a new chat goes on in the mode of the open one", async () => {
  const app = await start();
  await app.waitFor("label:Mode: build");
  await openChat(app, "Refactor the event queue");
  await app.press("label:Mode: build");
  await app.waitFor("label:Mode: plan");
  await app.keyboard.press("ctrl+shift+n");
  await app.waitFor("What should we build in");
  await app.waitFor("label:Mode: plan");
});

test("beside a wide panel the footer gives way, and what it lost is in one menu", async () => {
  const app = await start({ storage: { "vanish.settings": JSON.stringify({ introSeen: true, sidebarOpen: false, rightPanelWidth: 620 }) } });
  await app.waitFor(message);
  await app.keyboard.press("ctrl+b");
  await openChat(app, "Fix the flaky upload test");
  await app.keyboard.press("ctrl+b");
  await app.keyboard.press("ctrl+alt+b");
  await app.setViewport(982, 700);
  await app.type(message, "Look again");
  await app.waitFor("id:more");
  const row = ["label:Attach", "id:more", "id:model", "id:stop", "id:send"].map((control) => app.layout(control)!);
  for (const [index, box] of row.entries()) if (index > 0) expect(box.x >= row[index - 1]!.x + row[index - 1]!.width).toBe(true);
  await app.press("id:more");
  await app.press("role:radio[Supervised]");
  await app.waitUntil(() => !app.shows("role:radio[Supervised]"));
  expect(app.shows("id:permissions")).toBe(false);
});

test("the open meter says what fills the context, or why that is not known", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.press("role:button[Context 31% full]");
  await app.waitFor("orchard/CLAUDE.md");
  const told = app.texts();
  expect(told.slice(told.indexOf("61k of 200k tokens") + 1).slice(0, 8)).toEqual(["Messages", "36k", "System tools", "13k", "MCP tools", "6k", "github", "4k"]);
  await app.keyboard.press("escape");
  await app.waitFor("MCP tools", { state: "gone" });
  await change(app, { thread: "queue", set: { parts: null } });
  await app.press("role:button[Context 31% full]");
  await app.waitFor("What fills it is known only while the agent's program runs. It starts with your next message.");
  expect(app.texts().includes("MCP tools")).toBe(false);
});

test("without a connection nothing is sent and the text stays", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await change(app, { thread: "queue", set: { connected: false } });
  await app.type(message, "keep me");
  await app.keyboard.press("enter");
  await app.waitFor("Not connected: message not sent");
  expect(text(app)).toBe("keep me");
  expect(sentOf(app, "send").length).toBe(0);
});

test("a prompt put aside comes back", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "for later");
  await app.keyboard.press("ctrl+s");
  await app.waitUntil(() => text(app) === "");
  await app.press("label:Stash, 1 prompt");
  await app.press("label:Take back: for later");
  await app.waitUntil(() => text(app) === "for later");
});

test("the first message makes the chat, opens it and carries where it works", async () => {
  const app = await start();
  await app.waitFor("id:strip");
  await app.type(message, "Write the setup guide");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "send").length === 1);
  expect(sentOf(app, "send")[0].workspace).not.toBe(null);
  await app.waitUntil(() => !app.shows("id:strip"));
  expect(text(app)).toBe("");
});

test("the page keys scroll the chat, and in a long text the text first", async () => {
  const app = await start({ height: 680 });
  await openChat(app, "Refactor the event queue");
  const place = () => app.layout("id:chat-rows >> Add clamp next to sum and run the tests.")?.y ?? -Infinity;
  await app.wait(300);
  const end = place();
  await app.keyboard.press("pageup");
  await app.waitUntil(() => place() > end);
  await app.keyboard.press("end");
  await app.waitUntil(() => place() === end);
  await app.keyboard.press("home");
  await app.waitUntil(() => place() > end);
  const top = place();
  await app.type(message, Array.from({ length: 40 }, (_, line) => `line ${line}`).join("\n"));
  await app.keyboard.press("pageup");
  await app.wait(200);
  expect(place()).toBe(top);
  await app.keyboard.press("x");
  expect(text(app)!.endsWith("line 39")).toBe(true);
});

test("a project's own worktree commands are agreed to before the first message goes out", async () => {
  const app = await start();
  await app.waitFor("id:strip");
  const project = { server: "local", project: "harbor", folder: "C:/work/harbor-api", repositories: [], worktreeByDefault: true, fromOriginByDefault: false };
  await app.host.send("git", { projects: [{ ...project, commands: [{ kind: "create", command: "pnpm install", approved: false }] }] });
  await app.waitFor("New worktree");
  await app.type(message, "Try it");
  await app.keyboard.press("enter");
  await app.waitFor("pnpm install");
  await app.press("role:button[Cancel]");
  await app.wait(200);
  expect(text(app)).toBe("Try it");
  expect(sentOf(app, "send")).toEqual([]);
  await app.press("id:send");
  await app.press("role:button[Approve and continue]");
  await app.waitUntil(() => sentOf(app, "send").length === 1);
  expect(sentOf(app, "send")[0].workspace.mode).toBe("worktree");
});

test("a pasted key is asked about, and stays out of the message unless the user wants it there", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  const key = "sk-abcdefghijklmnop1234";
  await app.paste(message, { text: `OPENAI_API_KEY=${key}` });
  await app.waitFor("Keep the key out of the chat?");
  await app.press("role:button[Add to message]");
  await app.waitUntil(() => text(app)!.includes("key-2"));
  expect(text(app)).not.toContain(key);
  await app.paste(message, { text: key });
  await app.press("role:button[Paste as text]");
  await app.waitUntil(() => text(app)!.includes(key));
  // Keys within a longer text go without a question.
  await app.paste(message, { text: `first\n${key.replace("a", "b")}\nlast` });
  await app.waitUntil(() => text(app)!.includes("key-1"));
});

test("a prompt put aside comes back with the same key", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "for later");
  await app.keyboard.press("mod+s");
  await app.waitUntil(() => text(app) === "");
  await openChat(app, "Seed the database with sample orchards");
  await app.keyboard.press("mod+s");
  await app.waitUntil(() => text(app) === "for later");
});

test("an open list takes up skills that are found later, and the highlight stays", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "$");
  await app.waitFor("role:option[write-tests]");
  await app.keyboard.press("down");
  const skills = [["berth-plan", "Plans the berths", "Project"], ["release-notes", "Writes the notes", "Personal"]] as const;
  await change(app, { thread: "queue", set: { skills, skillsRead: "2026-12-25T10:00:00.000Z" } });
  await app.waitFor("role:option[berth-plan]");
  await app.keyboard.press("enter");
  await app.waitUntil(() => text(app) === "$release-notes ");
});

test("a colon and a skill put what the skill says into the message", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "First :revi");
  await app.waitFor("id:suggestions");
  await app.keyboard.press("enter");
  await app.waitUntil(() => text(app)!.startsWith("First Do what review"));
});

test("a request folds away and comes back with its keys", async () => {
  const app = await start();
  await openChat(app, "Add rate limits to the public routes");
  await app.waitFor("Allow once");
  await app.press("label:Fold away");
  await app.waitUntil(() => !app.shows("Allow once"));
  await app.wait(500);
  await app.keyboard.press("alt+1");
  expect(sentOf(app, "decide").length).toBe(0);
  await app.press("label:Command approval, show");
  await app.waitFor("Allow once");
});

test("a plan starts in a new chat by its key", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await change(app, { thread: "queue", ask: "plan" });
  await app.waitFor("Implement in a new chat");
  await app.wait(500);
  await app.keyboard.press("alt+2");
  await app.waitUntil(() => sentOf(app, "implement").length === 1);
  expect(sentOf(app, "implement")[0].value.newChat).toBe(true);
  await app.waitUntil(() => !app.shows("role:header[Refactor the event queue]"));
});

test("a secret goes out once and never through the text", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await change(app, { thread: "queue", ask: "secret" });
  await app.waitFor("Save securely");
  await app.type("label:STRIPE_TEST_KEY", "hunter22");
  await app.press("role:button[Save securely]");
  await app.waitUntil(() => sentOf(app, "answerSecret").length === 1);
  expect(JSON.stringify(app.storage())).not.toContain("hunter22");
  expect(text(app)).toBe("");
});

test("dropped files are attached and Tab leaves the field", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.dropFiles("id:composer", ["file:///C:/work/shot.png", "file:///C:/work/notes.txt"]);
  await app.waitFor("notes.txt");
  await app.keyboard.press("tab");
  await app.keyboard.press("x");
  expect(text(app)).toBe("");
});

test("attached pictures open over the window, the arrows go through them", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.dropFiles("id:composer", ["file:///C:/work/before.png", "file:///C:/work/notes.txt", "file:///C:/work/after.png"]);
  await app.waitFor("after.png");
  await app.press("label:Preview before.png");
  await app.waitFor("before.png (1/2)");
  await app.press("label:Next");
  await app.waitFor("after.png (2/2)");
  await app.keyboard.press("escape");
  await app.waitUntil(() => app.count("id:picture") === 0);
  await app.keyboard.press("x");
  expect(text(app)).toBe("x");
});

test("a chat dragged from the list onto the message is named in it, its own is not", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "Compare with");
  await app.drag("role:button[Refactor the event queue]", message);
  expect(text(app)).toBe("Compare with");
  await app.drag("role:button[Seed the database with sample orchards]", message);
  await app.waitUntil(() => /^Compare with \[Seed the database with sample orchards\]\(\S+\) $/.test(text(app)!));
});

test("a digit in another field or a menu answers nothing", async () => {
  const app = await start();
  await openChat(app, "Add rate limits to the public routes");
  await app.waitFor("Allow once");
  await app.wait(500);
  await app.press("id:model");
  await app.waitFor("label:Models");
  await app.keyboard.press("1");
  await app.keyboard.press("alt+1");
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("label:Models"));
  await app.press("id:permissions");
  await app.waitFor("Supervised");
  await app.keyboard.press("1");
  await app.wait(100);
  expect(sentOf(app, "decide").length).toBe(0);
});

test("a dropped folder is named in the text, a secret is added under its name", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.dropFiles("id:composer", ["file:///C:/work/assets"]);
  await app.waitUntil(() => text(app)!.startsWith("[assets](C:/work/assets) "));
  await app.type(message, "/secret");
  await app.waitFor("id:suggestions");
  await app.keyboard.press("enter");
  await app.type("label:Name", "DEPLOY_KEY");
  await app.type("label:Value", "hunter22");
  await app.press("role:button[Add to message]");
  await app.waitUntil(() => text(app)!.startsWith("[assets](C:/work/assets) DEPLOY_KEY (saved in"));
  expect(JSON.stringify(app.storage())).not.toContain("hunter22");
});

test("a long history is summarized first unless it is to be kept", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await change(app, { thread: "queue", set: { compaction: 240_000 } });
  await app.type(message, "go on");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "send").length === 1);
  await app.press("label:Compact 240k tokens of history before sending");
  await app.type(message, "and on");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentOf(app, "send").length === 2);
  expect(sentOf(app, "send").map((value) => value.compactFirst)).toEqual([true, false]);
});

test("Enter ends a composition and does not send", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "ab");
  await app.compose(message, "か");
  await app.keyboard.press("enter");
  await app.wait(100);
  expect(sentOf(app, "send").length).toBe(0);
});

test("the shell's shortcuts work from the field, and Control and B makes a selection bold", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.type(message, "word");
  const sidebarOpen = () => JSON.parse(app.storage()["vanish.settings"]!).sidebarOpen !== false;
  expect(sidebarOpen()).toBe(true);
  await app.keyboard.press("ctrl+b");
  await app.waitUntil(() => !sidebarOpen());
  await app.keyboard.press("ctrl+b");
  await app.waitUntil(sidebarOpen);
  await app.keyboard.press("ctrl+a");
  await app.keyboard.press("ctrl+b");
  await app.waitUntil(() => text(app) === "**word**");
  expect(sidebarOpen()).toBe(true);
  await app.keyboard.press("ctrl+b");
  await app.waitUntil(() => text(app) === "word");
  await app.keyboard.press("ctrl+k");
  await app.waitFor("label:Command palette");
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("label:Command palette"));
  await app.type(message, "still selected");
  expect(text(app)).toBe("still selected");
});

test("of a chat and its side chat, the one used last has the shortcuts", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.press("label:Toggle right panel");
  await app.waitFor("Open a surface");
  await app.keyboard.press("s");
  await app.waitUntil(() => app.count(message) === 2);
  await app.waitUntil(() => sentOf(app, "startSideChat").length === 1);
  await app.wait(100);
  await app.keyboard.press("y");
  expect(app.value(`${message} >> nth=1`)).toBe("y");
  await change(app, { thread: "queue", ask: "command" });
  await app.waitFor("id:request");
  await app.wait(2000);
  await app.keyboard.press("alt+1");
  await app.wait(100);
  expect(sentOf(app, "decide").length).toBe(0);
  await app.type(`${message} >> nth=0`, "z");
  await app.wait(2000);
  await app.keyboard.press("alt+1");
  await app.waitUntil(() => sentOf(app, "decide").length === 1);
  await openChat(app, "Seed the database with sample orchards");
  await openChat(app, "Refactor the event queue");
  await app.waitUntil(() => app.count(message) === 2);
  await app.wait(100);
  await app.keyboard.press("w");
  expect(app.value(`${message} >> nth=0`)).toBe("zw");
});

test("a second chat in the folder of the open one is one shortcut away", async () => {
  const app = await start();
  await openChat(app, "Refactor the event queue");
  await app.keyboard.press("alt+n");
  await app.waitFor("role:header[New thread]");
  await app.waitFor("Current worktree");
  await app.type(message, "Look at the callers too");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sent(app).some((entry) => JSON.stringify(entry).includes("Look at the callers too")));
});

test("Control, Shift and H opens the list of computers for a new chat", async () => {
  const app = await open("../../fixtures/two-servers.tsx", { platform: "windows", width: 1280, height: 800, storage: settled, host: {} });
  await app.waitFor("role:button[Refactor the event queue]");
  await app.keyboard.press("mod+n");
  await app.waitFor("New thread in");
  await app.keyboard.press("enter");
  await app.waitFor("id:machine");
  await app.keyboard.press("mod+shift+h");
  await app.waitFor("Workshop (project not there)");
});
