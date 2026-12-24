import { expect, test } from "nsh/test";
import { start } from "./scenario";

const settings = (app: Awaited<ReturnType<typeof start>>) => JSON.parse(app.storage()["vanish.settings"] ?? "{}") as { firstRunPending?: boolean };

test("every step can be skipped, and then it does not come back", async () => {
  const app = await start({ firstRun: true, accounts: "fresh", projects: false });
  await app.waitFor("role:dialog[Set up your agents]");
  await app.waitFor("Step 1 of 3");
  await app.press("role:button[Skip]");
  await app.waitFor("role:dialog[Move over from Orca]");
  await app.press("role:button[Skip]");
  await app.waitFor("role:dialog[Add your first project]");
  await app.waitFor("Step 3 of 3");
  await app.press("role:button[Skip]");
  await app.waitUntil(() => !app.shows("role:dialog[Add your first project]"));
  await app.waitUntil(() => settings(app).firstRunPending === false);
});

test("an agent is installed and signed in on the first step", async () => {
  const app = await start({ firstRun: true, accounts: "fresh", projects: false });
  await app.press("role:button[Install Codex]");
  await app.waitFor("role:button[Sign in]");
  await app.press("role:button[Sign in]");
  await app.waitFor("label:Address of the last page");
  await app.type("label:Address of the last page", "http://localhost:1455/callback?code=1");
  await app.submit("label:Address of the last page");
  await app.waitFor("role:button[Continue]");
});

test("all agents are set up in one go, one sign-in after the other", async () => {
  const app = await start({ firstRun: true, accounts: "fresh", projects: false });
  await app.press("role:button[Set up all]");
  await app.waitFor("label:Code");
  expect(app.shows("label:Address of the last page")).toBe(false);
  await app.type("label:Code", "abc#def");
  await app.submit("label:Code");
  await app.waitFor("label:Address of the last page");
  await app.waitFor("role:button[Turn on Antigravity]");
  await app.waitFor("role:button[Continue]");
});

test("projects from Orca make the last step needless", async () => {
  const app = await start({ firstRun: true, projects: false });
  await app.press("role:button[Continue]");
  await app.waitFor("6 projects, 10 chats, 5 accounts and 2 servers can be taken over.");
  await app.press("role:button[Move over]");
  await app.waitFor("6 projects, 9 chats, 5 accounts and 2 servers added.");
  await app.press("role:button[Continue]");
  await app.waitUntil(() => settings(app).firstRunPending === false);
  expect(app.shows("role:dialog[Add your first project]")).toBe(false);
});

test("without Orca the step offers the chats of the programs", async () => {
  const app = await start({ firstRun: true, orca: "programs", projects: false });
  await app.waitFor("Step 1 of 3");
  await app.press("role:button[Continue]");
  await app.waitFor("role:dialog[Take over your chats]");
  await app.press("role:button[Move over]");
  await app.press("role:button[Continue]");
  await app.waitUntil(() => settings(app).firstRunPending === false);
});

test("without Orca and without chats there is no step for it", async () => {
  const app = await start({ firstRun: true, orca: "absent", projects: false });
  await app.waitFor("Step 1 of 2");
  await app.press("role:button[Continue]");
  await app.waitFor("role:dialog[Add your first project]");
});
