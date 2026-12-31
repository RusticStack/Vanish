import { expect, open, test } from "nsh/test";

test("retrying a move and editing during restore keeps both instructions on the new owner", async () => {
  const source = JSON.stringify(["desk", "source"]);
  const target = JSON.stringify(["laptop", "received"]);
  const app = await open("../fixtures/draft-memory.tsx", {
    width: 900, height: 500,
    storage: { ["vanish.move-note." + source]: "Original instruction" },
  });
  await app.waitFor("role:button[Move saved notes]");
  await app.press("role:button[Move saved notes]");
  await app.waitFor("Moved · Newer instruction");
  const saved = app.storage();
  const versions = JSON.parse(saved["vanish.move-notes." + target]!).entries;
  expect(versions.length).toBe(2);
  expect(versions[0].text).toBe("Newer instruction");
  expect(versions[1].text).toBe("Original instruction");
  expect(saved["vanish.move-note." + source] ?? "").toBe("");
});

test("browsing chats keeps mounted readers and edits awaiting their first save", async () => {
  const app = await open("../fixtures/draft-memory.tsx", {
    width: 900,
    height: 500,
    storage: {
      "vanish.draft.test/open": "first value",
      "vanish.contexts.test/open": JSON.stringify([{ kind: "mention", label: "original", id: "old", path: "original" }]),
    },
  });
  await app.waitFor("first value");
  await app.waitFor("original");
  await app.press("role:button[Browse and edit]");
  await app.waitFor("in progress / in progress / 2 saved");
  expect(app.shows("new value")).toBe(true);
  expect(app.shows("original and folder")).toBe(true);
});

test("an interrupted move leaves only the draft locations that received files", async () => {
  const key = (to: string) => ({ key: "new/local/test#" + to, startedAt: 1, incoming: true, preview: "" });
  const app = await open("../fixtures/draft-memory.tsx", {
    width: 900, height: 500,
    storage: { "vanish.unsent-chats": JSON.stringify([key("arrived"), key("empty")]) },
  });
  await app.waitFor("2 attachments");
  await app.press("role:button[Set aside files]");
  await app.waitFor("Destination recorded before ownership changed");
  await app.waitFor("3 attachments and 2 attachments");
  await app.waitUntil(() => !(app.storage()["vanish.unsent-chats"] ?? "").includes("incoming"));
  expect(app.storage()["vanish.unsent-chats"]!.includes("#empty")).toBe(false);
});

test("a failed swap gives the files back and keeps only the original draft", async () => {
  const app = await open("../fixtures/draft-memory.tsx", { width: 900, height: 500, storage: {} });
  await app.press("role:button[Fail a swap]");
  await app.waitFor("Attachment belongs to swap");
  const saved = app.storage();
  expect(saved["vanish.draft.new/local/swap"]).toBe("Keep this draft");
  expect(saved["vanish.contexts.new/local/swap"]!.includes("doc")).toBe(true);
  expect(saved["vanish.draft.new/local/swap#other"] ?? "").toBe("");
  expect(saved["vanish.contexts.new/local/swap#other"] ?? "").toBe("");
  expect(saved["vanish.unsent-chats"]!.includes("#other")).toBe(false);
});

test("retrying a stash transfer keeps later edits to the copy in the draft", async () => {
  const source = "vanish.contexts.stash/review";
  const app = await open("../fixtures/draft-memory.tsx", {
    width: 900, height: 500,
    storage: { [source]: JSON.stringify([{ kind: "mention", id: "doc", path: "notes", label: "Old" }]) },
  });
  await app.press("role:button[Retry restore]");
  await app.waitFor("Restored");
  const saved = app.storage();
  expect(saved[source] ?? "").toBe("");
  expect(JSON.parse(saved["vanish.contexts.test/open"]!).map((item: { label: string }) => item.label)).toEqual(["Edited"]);
});

test("a late receipt clears only an untouched copy of the complete message", async () => {
  const storage: Record<string, string> = {};
  const contexts = JSON.stringify([{ kind: "mention", id: "a", label: "a", path: "a" }]);
  const changed = ["typing", "comment", "files", "space"];
  for (const project of ["same", ...changed]) {
    storage[`vanish.draft.new/local/${project}`] = project === "space" ? "Review " : "Review";
    storage[`vanish.contexts.new/local/${project}`] = contexts;
  }
  const app = await open("../fixtures/draft-memory.tsx", { width: 900, height: 500, storage });
  await app.press("role:button[Check receipts]");
  await app.waitFor("Receipts checked");
  const saved = app.storage();
  expect(saved["vanish.draft.new/local/same"] ?? "").toBe("");
  expect(saved["vanish.contexts.new/local/same"] ?? "").toBe("");
  for (const project of changed) {
    expect(saved[`vanish.draft.new/local/${project}`]).toBe(project === "space" ? "Review " : "Review");
    expect(saved[`vanish.contexts.new/local/${project}`]).toBe(contexts);
  }
});
