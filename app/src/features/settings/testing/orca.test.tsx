import { expect, test } from "nsh/test";
import { page } from "./scenario";

test("histories without a usable folder are opt-in, including a missing project", async () => {
  const app = await page("orca");
  await app.waitFor("6 projects, 10 chats, 5 accounts and 2 servers");
  const search = "label:Search projects and chats";
  await app.type(search, "monad");
  const histories = "role:checkbox[Take histories without a project]";
  await app.waitFor("role:checkbox[Take the chat What is a monad?]");
  expect(app.shows(histories)).toBe(false);
  await app.clear(search);
  await app.waitFor(histories);
  expect(app.accessibility(histories)?.checked).toBe("false");
  await app.press(histories);
  await app.waitFor("6 projects, 11 chats, 5 accounts and 2 servers");
  await app.type(search, "tide tables");
  await app.press("role:checkbox[Take the chat Dashboard for the tide tables]");
  await app.waitFor("6 projects, 12 chats, 5 accounts and 2 servers");
  await app.press("role:button[Move over]");
  await app.waitFor("6 projects, 11 chats, 5 accounts and 2 servers added");
});

test("what Orca has is moved, each item says what became of it, and a second time adds nothing twice", async () => {
  const app = await page("orca");
  await app.waitFor("6 projects, 10 chats, 5 accounts and 2 servers");
  await app.press("role:button[Move over]");
  await app.waitFor("6 projects, 9 chats, 5 accounts and 2 servers added");
  await app.waitFor("Added. Sign in to it once, under Providers.");
  await app.press("Failed 1");
  await app.waitFor("Its transcript: the file ends in the middle of a line.");
  await app.press("role:button[Look again]");
  // The chat that failed is still to come; what is here is not taken twice.
  await app.waitFor("1 chat · 22 in Vanish already");
  await app.press("role:button[Move over]");
  await app.waitFor("Nothing added");
});

test("what was removed in Vanish comes back only when it is ticked", async () => {
  const app = await page("orca", { orca: "again" });
  await app.waitFor("1 chat · 18 in Vanish already");
  await app.waitFor("You removed it in Vanish. Tick it to take it again.");
  await app.press("role:checkbox[Take the project orchard]");
  await app.waitFor("1 project and 4 chats · 18 in Vanish already");
  await app.press("role:button[Move over]");
  await app.waitFor("1 project and 4 chats added");
});

test("a chat that is open in Orca is only taken as a copy", async () => {
  const app = await page("orca");
  await app.waitFor("2 chats are open in Orca");
  await app.press("role:button[Chats of lantern]");
  await app.waitFor("Open in Orca now. Vanish continues a copy: both go on, and neither sees what the other writes.");
  await app.press("role:checkbox[Take copies]");
  await app.waitFor("6 projects, 12 chats, 5 accounts and 2 servers");
  await app.press("role:button[Move over]");
  await app.waitFor("Added as a copy. The chat in Orca stays as it is.");
});

test("without Orca the chats of the programs are taken over, an old one only when it is ticked", async () => {
  const app = await page("orca", { orca: "programs" });
  await app.waitFor("role:header[Take over chats]");
  expect(app.shows("Accounts")).toBe(false);
  await app.press("role:button[Chats of lantern]");
  expect(app.accessibility("role:checkbox[Take the chat Try another build tool]")?.checked).toBe("false");
  await app.press("role:checkbox[Take the chat Try another build tool]");
  await app.press("role:button[Chats of no project]");
  await app.waitFor("It ran in your home folder, not in a project.");
  expect(app.shows("role:checkbox[Take the chat What does this error mean?]")).toBe(false);
  await app.press("role:button[Move over]");
  await app.waitFor("Look again");
  expect(app.shows("Orca is as it was")).toBe(false);
});

test("a project that is left out leaves its chats out too", async () => {
  const app = await page("orca");
  await app.waitFor("role:checkbox[Take the project orchard]");
  await app.press("role:checkbox[Take the project orchard]");
  await app.waitFor("5 projects, 7 chats, 5 accounts and 2 servers");
  await app.waitFor("0 of 3 chats");
});

test("search finds a chat inside a closed project", async () => {
  const app = await page("orca");
  await app.waitFor("label:Search projects and chats");
  await app.type("label:Search projects and chats", "importer");
  await app.waitFor("Flaky test in the importer");
  expect(app.shows("Login page keeps the old session")).toBe(false);
  await app.keyboard.press("escape");
  await app.waitUntil(() => app.value("label:Search projects and chats") === "");
});

test("a long list keeps its rows apart while it is searched, scrolled and shown whole again", async () => {
  const app = await page("orca", { orca: "large" });
  await app.waitFor("role:button[Chats of project-001]");
  await app.type("label:Search projects and chats", "fix");
  await app.waitFor("Fix the importer (1)");
  await app.wheel("Fix the importer (1)", { y: 3000 });
  await app.clear("label:Search projects and chats");
  await app.waitFor("Accounts");
  await app.press("role:checkbox[Take the project project-001]");
  await app.waitFor("0 of 7 chats");
});

test("addresses of accounts stay hidden, and one that Orca keeps needs a sign-in", async () => {
  const app = await page("orca");
  await app.waitFor("Needs one sign-in in Vanish: Orca keeps this one to itself.");
  expect(app.shows("ada@harbor.example")).toBe(false);
});

test("without Orca the page says so", async () => {
  const app = await page("orca", { orca: "absent" });
  await app.waitFor("Nothing to move over");
});

test("an Orca that could not be read is tried again", async () => {
  const app = await page("orca", { orca: "failed" });
  await app.waitFor("The chats could not be read");
  await app.press("role:button[Try again]");
  await app.waitFor("6 projects, 10 chats, 5 accounts and 2 servers");
});
