// The settings on a real connection: `node scripts/settings-live.mjs <vanish program> <empty
// folder>` makes projects and archived threads, starts the server with its replay provider and
// runs this file. A plain `nsh test` skips it.
import { expect, open, test, type App } from "nsh/test";
import { Live } from "vanish-native";

const LONG = { timeout: 30_000 };
const live = (name: string, body: () => Promise<void>) => (Live.fixtures() ? test.skip : test)(name, body, 240_000);

async function page(name: string) {
  const app = await open("./App.tsx", { platform: "windows", width: 1280, height: 900, storage: { "vanish.settings": JSON.stringify({ introSeen: true }) } });
  await app.waitFor("role:button[Work in harbor]", LONG);
  await app.openWithUrl(`vanish://settings/${name}`);
  await app.waitFor("label:Search settings");
  return app;
}
const saved = async (app: App) => {
  await app.wait(700);
  expect(app.texts().filter((text) => text.startsWith("Not saved"))).toEqual([]);
};
async function project(app: App, name: string) {
  await app.waitFor(`role:button[Settings of ${name}]`, LONG);
  await app.press(`role:button[Settings of ${name}]`);
  await app.waitFor("role:button[Choose an icon]", LONG);
}

live("a setting is saved, goes back, and is changed again", async () => {
  const app = await page("maintenance");
  await app.waitUntil(() => app.enabled("role:switch[Keep awake while agents work]"), LONG);
  await app.press("role:switch[Keep awake while agents work]");
  await app.waitFor("label:Reset Keep awake while agents work");
  await saved(app);
  await app.press("label:Reset Keep awake while agents work");
  await app.waitUntil(() => !app.shows("label:Reset Keep awake while agents work"));
  await saved(app);
  await app.press("role:switch[Keep awake while agents work]");
  await app.waitFor("label:Reset Keep awake while agents work");
  await saved(app);
});

live("a project sets its own value", async () => {
  const app = await page("threads");
  await app.waitUntil(() => app.enabled("role:switch[Auto-settle merged threads]"), LONG);
  await app.press("label:Project");
  await app.press("role:option[harbor]");
  await app.waitFor("role:button[Auto-settle merged threads: Inherited. Show where the value comes from]", LONG);
  await app.press("role:switch[Auto-settle merged threads]");
  await app.waitFor("role:button[Auto-settle merged threads: Set for this project. Show where the value comes from]");
  await saved(app);
});

live("a shortcut is taken away and comes back", async () => {
  const app = await page("keybindings");
  await app.type("label:Search keybindings", "diff toggle");
  await app.waitFor("role:button[/^More for Diff: Toggle/]", LONG);
  await app.press("role:button[/^More for Diff: Toggle/]");
  await app.press("role:menuitem[Unassign]");
  await app.waitFor("Unassigned", LONG);
  await app.wait(300);
  await app.press("role:button[/^More for Diff: Toggle/]");
  await app.press("role:menuitem[Reset to default]");
  await app.waitUntil(() => !app.shows("Unassigned"), LONG);
});

live("an archived thread comes back", async () => {
  const app = await page("archive");
  await app.waitFor("Draft the landing page", LONG);
  await app.press("role:button[Unarchive Split the upload worker]");
  await app.waitUntil(() => !app.shows("role:button[Unarchive Split the upload worker]"), LONG);
  expect(app.shows("role:button[Unarchive Draft the landing page]")).toBe(true);
});

live("a scheduled task is made on a branch, paused, and deleted", async () => {
  const app = await page("scheduled");
  await app.press("role:button[New task]");
  await app.type("label:Title", "Tidy up");
  await app.type("label:Prompt", "Remove dead code.");
  await app.press("role:tab[Every interval]");
  await app.press("role:button[Create task]");
  await app.waitFor("role:switch[Run Tidy up]", LONG);
  await app.press("role:switch[Run Tidy up]");
  await app.waitUntil(() => app.texts().some((text) => text.endsWith("· Paused")), LONG);
  await app.press("role:button[Actions for Tidy up]");
  await app.press("role:menuitem[Delete]");
  await app.press("role:alertdialog >> role:button[Delete]");
  await app.waitUntil(() => !app.shows("role:switch[Run Tidy up]"), LONG);
});

live("a project gets a name and actions, also from its file", async () => {
  const app = await page("projects");
  await project(app, "lantern");
  await app.clear("label:Name");
  await app.type("label:Name", "Paper lantern");
  await app.submit("label:Name");
  await app.waitUntil(() => app.value("label:Name") === "Paper lantern", LONG);
  await app.press("role:button[Add an action]");
  await app.type("role:dialog[Add action] >> label:Name", "Migrate");
  await app.type("role:dialog[Add action] >> label:Command", "echo migrate");
  await app.press("role:button[Save action]");
  await app.waitFor("role:button[Edit Migrate]", LONG);
});

live("two checkouts of a repository are one project, can be kept apart, and one goes", async () => {
  const app = await page("projects");
  await project(app, "atlas");
  await app.waitFor("Remove this project everywhere", LONG);
  await app.clear("label:Name");
  await app.type("label:Name", "Atlas");
  await app.submit("label:Name");
  await app.press("role:combobox[/^Grouping rule for .+\\Watlas on /]");
  await app.press("role:option[Keep separate]");
  await app.waitFor("role:button[Remove the project]");
  await app.press("role:combobox[/^Grouping rule for /]");
  await app.press("role:option[Default (Group by repository)]");
  await app.press("role:button[/^Remove the checkout .+atlas-copy on /]");
  await app.press("role:alertdialog >> role:button[Remove checkout]");
  await app.waitFor("role:button[Remove the project]", LONG);
});

live("an action of the project's file is taken over", async () => {
  const app = await page("projects");
  await project(app, "harbor");
  await app.press("role:button[Take from the project's file]");
  await app.press("role:menuitem[Lint]");
  await app.waitFor("role:button[Edit Lint]", LONG);
});

live("a password manager is added and removed", async () => {
  const app = await page("secrets");
  await app.press("role:button[Add provider]");
  await app.type("label:Name", "Work");
  await app.type("label:Account", "work.example.test");
  await app.press("role:button[Add account]");
  await app.waitFor("1Password · work.example.test", LONG);
  await app.press("role:button[Remove Work]");
  await app.press("role:alertdialog >> role:button[Remove]");
  await app.waitFor("No password manager", LONG);
});

// A replay server has no account of Codex or Antigravity, so nothing is found in an agent here.
live("an MCP server is added, changed and removed", async () => {
  const app = await page("tools");
  await app.waitFor("No MCP servers found", LONG);
  await app.press("role:button[Add server]");
  await app.type("label:Name", "notes");
  await app.type("label:Command", "notes-mcp");
  await app.press("role:dialog[Add an MCP server] >> role:button[Add server]");
  await app.press("role:button[Edit notes]");
  await app.type("label:Arguments, one per line", "--all");
  await app.press("role:button[Save]");
  await app.waitFor("notes-mcp --all", LONG);
  await app.press("role:button[Remove notes from Vanish]");
  await app.press("role:alertdialog >> role:button[Remove]");
  await app.waitUntil(() => !app.shows("role:button[Edit notes]"), LONG);
});

live("diagnostics measure the server and know its version and its log", async () => {
  const app = await page("diagnostics");
  await app.waitFor("Server PID", LONG);
  await app.waitFor("text:/^Runs on (Windows|Linux|macOS)/", LONG);
  await app.waitFor("text:/^What the server did and what failed, in .+logs\\.$/", LONG);
});

live("GitHub says that its program is missing", async () => {
  const app = await page("source-control");
  await app.waitFor("The GitHub CLI is not installed", LONG);
});
