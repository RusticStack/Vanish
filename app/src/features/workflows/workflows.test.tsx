import { expect, open, test, type ClockOptions } from "nsh/test";
import { draftOf } from "./draft";
import { chip, duration, nthTry, stepTime } from "./words";

const settings = JSON.stringify({ introSeen: true });
const start = async (sample: object = {}, width = 1360, storage: Record<string, string> = {}, clock?: ClockOptions) => {
  const app = await open("../../../App.tsx", { platform: "windows", width, height: 860, clock, host: {}, storage: { "vanish.settings": settings, "vanish.sample.workflows": JSON.stringify(sample), ...storage } });
  await app.openWithUrl("vanish://workflows");
  return app;
};
type App = Awaited<ReturnType<typeof start>>;
const gone = (app: App, what: string) => app.waitUntil(() => !app.shows(what));

test("times are told as people say them", () => {
  expect([0.4, 340, 4230, 59_600, 185_000, 7_800_000, 7_205_000].map(duration)).toEqual(["1ms", "340ms", "4.2s", "1m 0s", "3m 5s", "2h 10m 0s", "2h 5s"]);
  expect([40, 1000, 4230, 9960, 61_000].map(stepTime)).toEqual(["0.1s", "1s", "4.2s", "10s", "1m 1s"]);
  expect([1, 2, 3, 4, 11, 12, 13, 21, 112].map(nthTry)).toEqual(["1st try", "2nd try", "3rd try", "4th try", "11th try", "12th try", "13th try", "21st try", "112th try"]);
  expect(["fix-issue", "review", "Ärger melden"].map((name) => chip(name, 5).letters)).toEqual(["FI", "RE", "ÄM"]);
});

test("a draft follows the file until it has edits of its own", async () => {
  const draft = draftOf("a", null);
  draft.disk("b");
  expect([draft.text(), draft.dirty(), draft.adopted()]).toEqual(["b", false, 1]);
  draft.type("b!");
  draft.disk("c");
  expect([draft.text(), draft.stale()]).toEqual(["b!", true]);
  // Without edits of its own again, the changed file shows.
  draft.type("b");
  expect([draft.text(), draft.stale(), draft.dirty()]).toEqual(["c", false, false]);

  draft.type("mine");
  let answer!: (change: { changed: boolean; problems: [] }) => void;
  const saved = draft.save(() => new Promise((done) => (answer = done)));
  expect(draft.saving()).toBe(true);
  // Its own echo from the disk is no change, somebody else's after it is.
  draft.disk("mine");
  expect(draft.stale()).toBe(false);
  draft.disk("theirs");
  answer({ changed: true, problems: [] });
  await saved;
  expect([draft.dirty(), draft.stale(), draft.saving()]).toEqual([false, true, false]);

  draft.type("again");
  await draft.save(async () => ({ changed: false, problems: [{ message: "no steps", line: 3 }] }));
  expect([draft.dirty(), draft.written(), draft.problems().length]).toEqual([true, false, 1]);
  await draft.save(async () => {
    throw new Error("away");
  });
  expect(draft.failure()).toBe("away");
  draft.adopt();
  expect([draft.text(), draft.problems().length, draft.failure()]).toEqual(["theirs", 0, null]);
});

test("an undo during a workflow save survives both a lost reply and a restart", async () => {
  const draft = draftOf("before", null);
  draft.type("sent");
  let fail!: (error: Error) => void;
  const saving = draft.save(() => new Promise((_, reject) => (fail = reject)));
  expect(draft.snapshot()).toEqual({ base: "before", text: "sent", queued: true });
  draft.type("before");
  const copy = draft.snapshot();
  expect(copy.queued).toBe(false);
  const arrived = draftOf(copy.base, copy.text);
  arrived.disk("sent");
  expect([arrived.text(), arrived.dirty()]).toEqual(["before", true]);
  const refused = draftOf(copy.base, copy.text);
  refused.disk("before");
  expect([refused.text(), refused.dirty()]).toEqual(["before", false]);
  fail(new Error("offline"));
  await saving;
  draft.disk("sent");
  expect([draft.text(), draft.dirty()]).toEqual(["before", true]);
  await draft.save(async (text, expected) => {
    expect([text, expected]).toEqual(["before", "sent"]);
    return { changed: true, problems: [] };
  });
  expect(draft.dirty()).toBe(false);
});

test("questions are answered by key, one after the other", async () => {
  const app = await start();
  await app.press("role:tab[Needs you]");
  await app.waitFor("4 waiting");
  // The oldest first: a paused run waits for a person too.
  await app.waitFor("Paused at write the fix");
  await app.keyboard.press("j");
  await app.waitFor("Merge the fix for the sidebar?");
  await app.waitFor("What the run did");
  await app.keyboard.press("1");
  await app.waitFor("Answer Merge? Press");
  await app.keyboard.press("escape");
  await gone(app, "Answer Merge? Press");
  await app.keyboard.press("3");
  await app.keyboard.press("enter");
  // The next one that waits; the last one stays in the list with its answer.
  await app.waitFor("Publish 0.26.0 now?");
  await app.waitFor("3 waiting · 1 answered");
  await app.keyboard.press("k");
  await app.waitFor("Paused at write the fix");
});

test("a choice that needs a reason waits for it", async () => {
  const app = await start();
  await app.waitFor("Merge the fix for the sidebar?");
  await app.keyboard.press("2");
  await app.waitFor("Ask for changes needs a reason. Write it, then press");
  await app.type("label:Reason for Merge the fix for the sidebar?", "One case is missing");
  await app.keyboard.press("ctrl+enter");
  // All runs stays with the run.
  await app.waitFor("What happened");
});

test("a refused answer says why and stays open", async () => {
  const app = await start({ refuses: "The run ended a moment ago." });
  await app.waitFor("Merge the fix for the sidebar?");
  await app.press("role:button[Merge. Squashes and merges, then deletes the branch.]");
  await app.waitFor("Not answered: The run ended a moment ago. Nothing changed; try again.");
});

test("a run tells its steps, and a paused one goes on", async () => {
  const app = await start();
  await app.press("role:button[Copying a table loses its header, Paused, 41m ago]");
  await app.waitFor("Paused at write the fix");
  await app.waitFor("Only the failed step runs again; what finished before it is kept.");
  await app.press("role:button[find the cause, The key of a row held its index., 5m 0s]");
  await app.waitFor("The key of a row held its index, so moving a row made all rows below it anew.");
  await app.press("role:button[write the fix, The agent's program ended before it answered., 6m 0s]");
  await app.press("role:button[Resume]");
  await app.waitFor("Watch live");
  await app.press("role:button[Stop]");
  await app.waitFor("Its agents stop and the run cannot be resumed.");
  await app.press("role:button[Cancel run]");
  await gone(app, "Watch live");
  await app.waitFor("Cancelled");
});

test("the run of a question lies over it", async () => {
  const app = await start();
  await app.waitFor("Merge the fix for the sidebar?");
  await app.keyboard.press("o");
  await app.waitFor("Back to decision");
  await app.press("role:button[Review the fix, approved, 16m 0s]");
  await app.press("role:button[Open run]");
  await app.waitFor("Part of Sidebar jumps when a thread finishes");
  await app.press("Part of Sidebar jumps when a thread finishes");
  await app.waitFor("Merge the fix for the sidebar?");
});

test("the filter narrows both lists", async () => {
  const app = await start();
  await app.waitFor("12 runs · 4 waiting on you");
  await app.keyboard.press("/");
  await app.type("label:Filter runs", "nightly");
  await app.waitFor("2 runs · 4 waiting on you");
  await app.keyboard.press("escape");
  await app.press("role:button[Show 2 skipped]");
  await app.clear("label:Filter runs");
  await app.waitFor("14 runs · 4 waiting on you");
});

const editing = { "vanish.settings": JSON.stringify({ introSeen: true, agentsOnQuit: "keep" }) };
const release = async (app: App) => {
  await app.press("role:button[Definitions]");
  await app.waitFor("role:button[release.yaml]");
  await app.press("role:button[release.yaml]");
  await app.waitFor("id:workflow-file");
};
const offlineEdit = async (clock?: ClockOptions) => {
  const app = await start({}, 1360, editing, clock);
  await release(app);
  await app.host.send("workflow-connection", "offline");
  await app.waitFor("Not connected");
  await app.keyboard.press("ctrl+home");
  await app.type("id:workflow-file", "# my edit\n");
  return app;
};

test("an offline workflow save reaches the server after reconnecting", async () => {
  const app = await offlineEdit();
  await app.keyboard.press("ctrl+s");
  await app.waitFor("Waiting for connection");
  expect(app.storage()["fixture.workflow.saved"]).toBe(undefined);
  await app.host.send("workflow-connection", "online");
  await app.waitUntil(() => app.storage()["fixture.workflow.refreshed"] === "yes");
  await app.waitFor("Saved and running");
  expect(app.storage()["fixture.workflow.saved"]).toBe(app.value("id:workflow-file"));
  expect(app.storage()["fixture.workflow.saved"]).toContain("# my edit");
  await app.quitRequest();
  await app.waitUntil(() => app.quit());
  expect(app.storage()["vanish.workflow-drafts"]).toBe(undefined);
});

test("an offline workflow save survives a restart even with the editor closed", async () => {
  const app = await offlineEdit();
  await app.press("role:button[Save]");
  await app.waitFor("Waiting for connection");
  await app.press("Definitions");
  await app.quitRequest();
  await app.waitUntil(() => app.quit());
  expect(app.storage()["fixture.workflow.saved"]).toBe(undefined);
  const again = await start({}, 1360, app.storage());
  await again.waitUntil(() => Boolean(again.storage()["fixture.workflow.saved"]));
  expect(again.storage()["fixture.workflow.saved"]).toContain("# my edit");
  await again.waitUntil(() => !again.storage()["vanish.workflow-drafts"]);
});

test("an offline workflow save and its cancellation survive an abrupt stop", async () => {
  const app = await offlineEdit({});
  await app.keyboard.press("ctrl+s");
  await app.waitFor("Waiting for connection");
  const requested = app.storage();
  await app.keyboard.press("x");
  await app.waitFor("Not connected");
  const canceled = app.storage();
  const saved = await start({}, 1360, requested);
  await saved.waitUntil(() => Boolean(saved.storage()["fixture.workflow.saved"]));
  expect(saved.storage()["fixture.workflow.saved"]).toContain("# my edit");
  const local = await start({}, 1360, canceled);
  await release(local);
  expect(local.value("id:workflow-file")).toBe(app.value("id:workflow-file"));
  expect(local.storage()["fixture.workflow.saved"]).toBe(undefined);
});

test("editing again keeps an offline workflow local until Save is chosen again", async () => {
  const app = await offlineEdit();
  await app.keyboard.press("ctrl+s");
  await app.waitFor("Waiting for connection");
  await app.type("id:workflow-file", "# later\n");
  await app.waitFor("Not connected");
  const text = app.value("id:workflow-file");
  await app.quitRequest();
  await app.waitUntil(() => app.quit());
  const again = await start({}, 1360, app.storage());
  await again.host.send("workflow-connection", "offline");
  await release(again);
  expect(again.value("id:workflow-file")).toBe(text);
  await again.host.send("workflow-connection", "online");
  await again.waitUntil(() => again.storage()["fixture.workflow.refreshed"] === "yes");
  expect(again.storage()["fixture.workflow.saved"]).toBe(undefined);
  await again.press("role:button[Discard changes]");
  await again.waitUntil(() => !again.storage()["vanish.workflow-drafts"]);
});

test("undoing the last offline workflow edit keeps the recovered editor open", async () => {
  const app = await start({}, 1360, editing);
  await release(app);
  await app.host.send("workflow-disk", "");
  await app.waitUntil(() => app.value("id:workflow-file") === "");
  await app.host.send("workflow-connection", "offline");
  await app.type("id:workflow-file", "# first");
  await app.quitRequest();
  await app.waitUntil(() => app.quit());
  const again = await start({}, 1360, app.storage());
  await again.host.send("workflow-connection", "offline");
  await release(again);
  expect(again.value("id:workflow-file")).toBe("# first");
  await again.clear("id:workflow-file");
  await again.type("id:workflow-file", "# second");
  expect(again.value("id:workflow-file")).toBe("# second");
});

test("a conflicting offline save requires a review of the version being replaced", async () => {
  const app = await offlineEdit();
  await app.keyboard.press("ctrl+s");
  await app.waitFor("Waiting for connection");
  await app.host.send("workflow-disk", "# changed elsewhere\n");
  await app.host.send("workflow-connection", "online");
  await app.waitFor("role:button[Review]");
  expect(app.storage()["fixture.workflow.saved"]).toBe(undefined);
  expect(app.value("id:workflow-file")).toContain("# my edit");
  await app.keyboard.press("ctrl+s");
  await app.waitFor("label:Version on disk");
  expect(app.value("label:Version on disk")).toContain("# changed elsewhere");
  await app.host.send("workflow-disk", "# changed again\n");
  await app.waitFor("The file changed again. Close this window and review the latest version.");
  await app.press("role:button[Keep editing]");
  await gone(app, "label:Version on disk");
  await app.press("role:button[Review]");
  await app.waitFor("label:Version on disk");
  expect(app.value("label:Version on disk")).toContain("# changed again");
  await app.press("role:button[Replace on disk]");
  await app.waitFor("Saved and running");
  expect(app.storage()["fixture.workflow.saved"]).toContain("# my edit");
});

test("a conflicting offline save in the background leaves Review usable when reopened", async () => {
  const app = await offlineEdit();
  await app.keyboard.press("ctrl+s");
  await app.waitFor("Waiting for connection");
  await app.press("Definitions");
  await app.waitFor("role:button[release.yaml]");
  await app.host.send("workflow-disk", "# changed outside the editor\n");
  await app.host.send("workflow-connection", "online");
  const notice = "Could not save release.yaml";
  await app.waitFor(notice);
  await app.press("role:button[release.yaml]");
  await app.waitFor("role:button[Review]");
  await gone(app, notice);
  await app.press("role:button[Review]");
  await app.waitFor("label:Version on disk");
  expect(app.value("label:Version on disk")).toContain("# changed outside the editor");
  expect(app.value("id:workflow-file")).toContain("# my edit");
});

test("an offline workflow save cannot silently recreate a deleted file", async () => {
  const app = await offlineEdit();
  await app.keyboard.press("ctrl+s");
  await app.waitFor("Waiting for connection");
  await app.host.send("workflow-disk", null);
  await app.host.send("workflow-connection", "online");
  await app.waitFor("role:button[Review]");
  expect(app.storage()["fixture.workflow.saved"]).toBe(undefined);
  await app.press("role:button[Review]");
  await app.waitFor("role:button[Recreate]");
  await app.press("role:button[Recreate]");
  await app.waitFor("Saved and running");
  expect(app.storage()["fixture.workflow.saved"]).toContain("# my edit");
});

test("a file is written, refused with its line, and saved", async () => {
  const app = await start();
  await app.press("role:button[Definitions]");
  await app.waitFor("nightly.yaml");
  await app.press("role:button[nightly.yaml, does not load]");
  await app.waitFor("The file on disk does not load. The last version that did keeps running.");
  await app.waitFor("Line 12:");
  await app.rightClick("nightly.yaml");
  await app.press("role:menuitem[Open with]");
  await app.press("role:menuitemcheckbox[VS Code]");
  await app.press("Definitions");
  await app.press("role:button[New file]");
  await app.type("label:File name", "greet");
  await app.keyboard.press("enter");
  await app.waitFor("Unsaved changes");
  // Leaving loses nothing.
  await app.press("Definitions");
  await app.press("role:button[greet.yaml]");
  await app.press("role:button[Save]");
  await app.waitFor("Saved and running");
  await app.press("role:button[Delete]");
  await app.waitFor("Delete greet.yaml?");
  await app.press("role:alertdialog[Delete greet.yaml?] >> role:button[Delete]");
  await app.waitFor("release.yaml");
  await gone(app, "greet.yaml");
});

test("servers without runs say why", async () => {
  await (await start({ state: "off" })).waitFor("Workflows are off");
  await (await start({ state: "loading" })).waitFor("label:Loading workflow runs");
  const empty = await start({ state: "empty" });
  await empty.waitFor("No workflow runs yet");
  await empty.waitFor("role:button[Read the guide]");
});

test("ten thousand runs open at once and only those in view are drawn", async () => {
  const app = await start({ many: 10_000 });
  await app.waitFor("10012 runs · 4 waiting on you");
  expect(app.count("Invented run")).toBeLessThan(60);
  await app.scroll("id:workflow-list", 3000);
  await app.keyboard.press("j");
});
