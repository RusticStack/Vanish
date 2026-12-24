// Git on a real connection: `node scripts/git-live.mjs <vanish program> <empty folder>` makes
// repositories with bare ones as their remotes, starts the server with its replay provider and
// runs this file. A plain `nsh test` skips it. Each test uses a repository of its own.
import { expect, open, test, type App } from "nsh/test";
import { Live } from "vanish-native";

const LONG = { timeout: 30_000 };
const live = (name: string, body: () => Promise<void>) => (Live.fixtures() ? test.skip : test)(name, body, 240_000);

const start = () =>
  open("./App.tsx", { platform: "windows", width: 1280, height: 860, storage: { "vanish.settings": JSON.stringify({ introSeen: true }) } });
async function chat(title: string) {
  const app = await start();
  await app.waitFor(`role:button[${title}]`, LONG);
  await app.press(`role:button[${title}]`);
  await app.waitFor("id:git", LONG);
  return app;
}
/** Presses what may still be busy, or away for the ten seconds in which the row says what was done. */
const press = async (app: App, selector: string) => {
  await app.waitFor(selector, LONG);
  await app.waitUntil(() => app.enabled(selector), LONG);
  await app.press(selector);
};
const commit = async (app: App) => {
  await press(app, "role:button[Git action options]");
  await app.waitFor("role:menuitem[Commit]");
  await app.press("role:menuitem[Commit]");
  await app.waitFor("Commit changes");
};

live("chosen files are committed, and the default branch is pushed after a question", async () => {
  const app = await chat("Work in harbor");
  await app.waitFor("role:button[Branch: main]", LONG);
  await app.waitFor("role:button[Commit & push]", LONG);
  await commit(app);
  await press(app, "role:button[Edit]");
  await app.waitFor("label:Include src/new.ts", LONG);
  await app.press("label:Include src/b.ts");
  await app.type("label:Commit message", "Take two files");
  await app.press("role:button[Commit]");
  await app.waitFor("text:/^Committed [0-9a-f]{7}/", LONG);
  await app.waitFor("Take two files");
  // src/b.ts is left, one line shorter than before.
  await press(app, "role:button[Git action options]");
  await app.waitUntil(() => app.enabled("role:menuitem[Push]"), LONG);
  await app.press("role:menuitem[Push]");
  await app.waitFor("Push to default ref?");
  await app.press("role:button[Push to main]");
  await app.waitFor("text:/^Pushed/", LONG);
});

live("branches are listed, searched, made and checked out", async () => {
  const app = await chat("Work in trees");
  await app.waitFor("role:button[Branch: main]", LONG);
  await press(app, "role:button[Branch: main]");
  await app.type("label:Search refs", "work here");
  await app.waitFor('Create new ref "work-here"', LONG);
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Branch: work-here]", LONG);
  await app.waitFor("label:Search refs", { state: "gone" });
  await press(app, "role:button[Branch: work-here]");
  await app.waitFor("label:side, worktree", LONG);
  await app.press("label:main, default");
  await app.waitFor("role:button[Branch: main]", LONG);
});

live("a long list of branches arrives in pages", async () => {
  const app = await chat("Work with many branches");
  await app.waitFor("role:button[Branch: main]", LONG);
  await press(app, "role:button[Branch: main]");
  await app.waitFor("text:/^Showing 100 of 12\\d refs/", LONG);
  await app.type("label:Search refs", "topic/77");
  await app.waitFor("label:topic/77", LONG);
  expect(app.count("label:topic/7")).toBe(0);
});

live("a branch that is behind is pulled", async () => {
  const app = await chat("Work in lantern");
  await app.waitFor("role:button[Pull]", LONG);
  await press(app, "role:button[Pull]");
  await app.waitFor("Updated main from origin/main", LONG);
  await app.waitFor("role:button[Pull]", { ...LONG, state: "gone" });
});

live("a folder without Git gets a repository", async () => {
  const app = await chat("Work in a plain folder");
  await app.waitFor("role:button[Initialize Git]", LONG);
  await app.press("role:button[Initialize Git]");
  await app.waitFor("role:button[Branch: main]", LONG);
  await app.waitFor("text:/Uncommitted|vs /", LONG);
});

live("the repositories in a project's folder come with their own actions", async () => {
  const app = await chat("Work in several repositories");
  await app.waitFor("role:button[Other repositories...]", LONG);
  await app.press("role:button[Other repositories...]");
  await app.press("role:menuitem[web]");
  await app.waitFor("role:button[web, main]", LONG);
  // One that was just added is open already.
  await app.waitFor("label:Git actions for web", LONG);
});

live("a new chat starts from a branch of the project", async () => {
  const app = await start();
  await app.waitFor("role:button[Work in harbor]", LONG);
  await app.press("role:button[Work in harbor]");
  await app.waitFor("id:git", LONG);
  await app.keyboard.press("mod+n");
  await app.waitFor("New thread in", LONG);
  await app.type("label:Commands", "harbor");
  await app.waitUntil(() => app.count("lantern") === 1, LONG);
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Workspace: Current checkout]", LONG);
  // The card beside the new chat has the same choice.
  await press(app, "id:workspace");
  await app.press("label:New worktree");
  await app.waitFor("role:button[Branch: From main (remote)]", LONG);
});

live("a chat in a worktree shows the branch that is checked out there", async () => {
  const app = await chat("Work beside trees");
  await app.waitFor("role:button[Branch: side]", LONG);
});
