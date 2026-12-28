import { expect, open, test } from "nsh/test";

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
