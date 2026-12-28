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
