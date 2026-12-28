import { expect, test, type App } from "nsh/test";
import { page } from "./scenario";

async function choose(app: App, box: string, option: string) {
  await app.press(`role:combobox[${box}]`);
  await app.press(`role:option[${option}]`);
}

const server = (settings: unknown, more = {}) => ({ server: "local", settings, away: false, ...more });

test("the search finds a setting by its other words, opens its page and points it out", async () => {
  const app = await page("general");
  await app.keyboard.press("/");
  await app.type("label:Search settings", "caffeinate");
  await app.waitFor("role:button[Keep awake while agents work, Maintenance]");
  await app.submit("label:Search settings");
  await app.waitFor("role:switch[Keep awake while agents work]");
  await app.type("label:Search settings", "no such thing");
  await app.waitFor("No settings found");
  await app.clear("label:Search settings");
  await app.type("label:Search settings", "diff toggle");
  await app.press("role:button[Shortcuts for “diff toggle”, Keybindings]");
  await app.waitUntil(() => app.value("label:Search keybindings") === "diff toggle");
  await app.press("label:Clear settings search");
  await app.waitFor("role:button[Appearance]");
});

test("the arrow keys move the list of what the search found only when they reach its edge", async () => {
  const app = await page("general");
  await app.keyboard.press("/");
  await app.type("label:Search settings", "thread");
  const list = "label:Settings search results";
  const [first, fourth, last] = ["Thread notifications, General", "Thread pop-out windows, Labs", "Shortcuts for “thread”, Keybindings"].map((name) => `role:button[${name}]`);
  await app.waitFor(first!);
  const chosen = (row: string) => app.accessibility(row)?.selected === true;
  const inside = (row: string) => {
    const [box, at] = [app.layout(list)!, app.layout(row)];
    return !!at && at.y >= box.y && at.y + at.height <= box.y + box.height;
  };
  const top = app.layout(first!)!.y;
  for (let at = 0; at < 3; at++) await app.keyboard.press("down");
  await app.waitUntil(() => chosen(fourth!));
  expect(app.layout(first!)!.y).toBe(top);
  for (let at = 0; at < 4; at++) await app.keyboard.press("up");
  await app.waitUntil(() => chosen(last!) && inside(last!));
  // Other words are read from the first again.
  await app.type("label:Search settings", "s");
  await app.waitUntil(() => {
    const picked = app.accessibility(list)?.children.find((row) => row.selected);
    return !!picked && app.layout(`role:button[${picked.name}]`)?.y === top;
  });
  await app.keyboard.press("escape");
  await app.waitFor("role:button[Appearance]");
});

test("up and down change a number, starting from what is typed", async () => {
  const app = await page("threads");
  const field = "label:Auto-settle inactive threads in days";
  await app.waitUntil(() => app.value(field) === "7");
  await app.type(field, "0");
  await app.keyboard.press("up");
  await app.waitUntil(() => app.value(field) === "71");
  for (let at = 0; at < 3; at++) await app.keyboard.press("down");
  await app.waitUntil(() => app.value(field) === "68");
  // At most 90 days.
  await app.type(field, "9");
  await app.keyboard.press("up");
  await app.waitUntil(() => app.value(field) === "90");
});

test("a setting of this device applies at once, shows that it was changed and goes back", async () => {
  const app = await page("general");
  await app.waitFor("role:switch[Delete confirmation]");
  expect(app.shows("label:Reset Delete confirmation")).toBe(false);
  await app.press("role:switch[Delete confirmation]");
  await app.waitFor("label:Reset Delete confirmation");
  await app.press("label:Reset Delete confirmation");
  await app.waitUntil(() => !app.shows("label:Reset Delete confirmation"));
});

test("restoring the defaults names what it resets and asks first", async () => {
  const kept = { introSeen: true, browserCustomSearchUrl: "https://example.com/?q=%s", browserDefaultViewport: { width: 390, height: 844 }, browserDefaultProfileId: "work" };
  const app = await page("general", {}, { storage: { scenario: "{}", "vanish.settings": JSON.stringify(kept) } });
  await app.press("role:switch[Delete confirmation]");
  await app.press("role:switch[Archive confirmation]");
  await app.press("role:button[Restore device defaults]");
  await app.waitFor("This resets on this device: Archive confirmation, Delete confirmation, Custom search URL, Default viewport, Profile for new tabs. Settings of your servers stay.");
  await app.press("role:button[Restore defaults]");
  await app.waitUntil(() => !app.shows("label:Reset Delete confirmation") && !app.shows("label:Reset Archive confirmation"));
});

test("a saved model that writes no titles is shown as one that is not offered", async () => {
  const chosen = { instanceId: "antigravity", model: "gemini-3.4-pro" };
  const app = await page("threads", { settings: { servers: [server({ textGenerationModelSelection: chosen })] } });
  await app.press("role:combobox[Text generation model]");
  await app.waitFor("Not offered by any account now");
  expect(app.shows("Gemini 3.4 Pro")).toBe(false);
  await app.press("role:option[Claude Haiku 5]");
  await app.press("role:combobox[Text generation model]");
  await app.waitUntil(() => !app.shows("Not offered by any account now"));
});

test("a project shows where a value comes from, sets its own and gives it back", async () => {
  const app = await page("threads", { settings: { servers: [server({ sidebarAutoSettleOnMerge: false })] } });
  await app.waitFor("label:Reset Auto-settle merged threads");
  await choose(app, "Project", "harbor-api");
  await app.waitFor("role:button[Auto-settle merged threads: Inherited. Show where the value comes from]");
  await app.press("role:switch[Auto-settle merged threads]");
  await app.press("role:button[Auto-settle merged threads: Set for this project. Show where the value comes from]");
  await app.waitFor("Where the value comes from");
  await app.waitFor("All projects");
  await app.keyboard.press("escape");
  await app.press("label:Reset Auto-settle merged threads");
  await app.waitFor("role:button[Auto-settle merged threads: Inherited. Show where the value comes from]");
});

test("all projects show which of them differ, and one can be reset from there", async () => {
  const app = await page("threads");
  await choose(app, "Project", "orchard");
  await app.press("role:switch[Auto-settle merged threads]");
  await choose(app, "Project", "All projects");
  await app.press("role:button[Auto-settle merged threads: 1 projects set it themselves. Show them]");
  await app.press("label:Reset it in orchard");
  await app.waitUntil(() => !app.shows("1 project differs"));
});

test("a change waits for a server that is away and is kept", async () => {
  const app = await page("maintenance", { settings: { servers: [server({}, { away: true })] } });
  await app.press("role:switch[Keep awake while agents work]");
  await app.waitFor("Not saved yet: This computer is away. It is saved when the connection is back.");
  await app.press("role:button[Undo]");
  await app.waitUntil(() => !app.shows("Not saved yet: This computer is away. It is saved when the connection is back."));
});

test("a refused change says why, stays and can be tried again or undone", async () => {
  const app = await page("maintenance", { settings: { servers: [server({}, { refuses: "The settings file is read-only." })] } });
  await app.press("role:switch[Keep awake while agents work]");
  await app.waitFor("Not saved: The settings file is read-only.");
  await app.press("role:button[Try again]");
  await app.waitFor("Not saved: The settings file is read-only.");
  await app.press("role:button[Undo]");
  await app.waitUntil(() => !app.shows("Not saved: The settings file is read-only."));
});

test("servers that differ are shown as mixed and one change makes them the same", async () => {
  const app = await page("maintenance", { settings: { servers: [server({}), { server: "Workshop", settings: { keepAwakeWhileAgentsWork: false }, away: false }] } });
  await app.waitFor("The servers differ. A change goes to all of them.");
  await app.press("role:switch[Keep awake while agents work]");
  await app.waitUntil(() => !app.shows("The servers differ. A change goes to all of them."));
});

test("a damaged settings file is named where its settings are", async () => {
  const app = await page("general", { settings: { settingsFile: { path: "C:\\Users\\sam\\.vanish\\userdata\\settings.json", message: "expected value at line 3 column 5" } } });
  await app.waitFor("Expected value at line 3 column 5. Until it is repaired, this server runs on careful defaults and saves no setting.");
  await app.openWithUrl("vanish://settings/worktrees");
  await app.waitFor("C:\\Users\\sam\\.vanish\\userdata\\settings.json: expected value at line 3 column 5");
  await app.openWithUrl("vanish://settings/providers");
  await app.waitFor("role:button[Open file]");
  await app.waitUntil(() => app.texts().filter((text) => text.endsWith(" is damaged")).length === 1);
});

test("source control keeps its last answer until a refresh works, even when gt is missing", async () => {
  const missing = { cli: "Gitea CLI", title: "The Gitea CLI is not installed", ok: false, command: "gt auth login" };
  const off = { gitMissing: "Install Git.", providers: [{ cli: "GitHub CLI", title: "The GitHub CLI is not installed", ok: false }, missing] };
  const out = {
    providers: [
      { cli: "GitHub CLI", version: "2.83.1", title: "Not signed in to GitHub", ok: false, command: "gh auth login" },
      { cli: "Gitea CLI", version: "2.3.0", title: "Not signed in to Gitea", ok: false, command: "gt auth login" },
    ],
  };
  const back = { providers: [{ cli: "GitHub CLI", host: "github.com", title: "Signed in as octocat", ok: true }, missing] };
  const app = await page("source-control", { settings: { sourceControl: [off, out, "The server did not answer.", back] } });
  await app.waitFor("The GitHub CLI is not installed");
  expect(app.shows("Git is not installed")).toBe(true);
  expect(app.shows("The Gitea CLI is not installed")).toBe(true);
  await app.press("role:button[Check again]");
  await app.waitFor("Not signed in to GitHub");
  expect(app.shows("Git is not installed")).toBe(false);
  expect(app.shows("Not signed in to Gitea")).toBe(true);
  await app.press("role:button[Copy login command for GitHub CLI]");
  await app.waitUntil(() => app.clipboard() === "gh auth login");
  await app.press("role:button[Check again]");
  await app.waitFor("Could not check again: The server did not answer.");
  await app.press("role:button[Copy login command for Gitea CLI]");
  await app.waitUntil(() => app.clipboard() === "gt auth login");
  await app.press("role:button[Check again]");
  await app.waitFor("Signed in as octocat");
  expect(app.shows("The Gitea CLI is not installed")).toBe(true);
  expect(app.shows("Could not check again: The server did not answer.")).toBe(false);
});

test("each Gitea login command names its own site, including the port and base path", async () => {
  const app = await page("source-control");
  await app.waitFor("Signed in as lin");
  expect(app.shows("Signed in as ada")).toBe(true);
  expect(app.shows("Signed in as octocat")).toBe(true);
  expect(app.shows("Gitea CLI 2.3.0")).toBe(true);
  for (const host of ["https://code.example.org", "https://forge.example.org:3443/Team"]) {
    expect(app.shows(`text:${host}`)).toBe(true);
    await app.press(`role:button[Copy login command for ${host}]`);
    await app.waitUntil(() => app.clipboard() === `gt auth login --host ${host}`);
  }
});

test("protecting a busy PC is optional and can be reset", async () => {
  const app = await page("maintenance");
  const toggle = "role:switch[Protect this PC]";
  await app.waitFor(toggle);
  expect(app.accessibility(toggle)?.checked).toBe("false");
  await app.press(toggle);
  await app.waitFor("label:Reset Protect this PC");
  expect(app.accessibility(toggle)?.checked).toBe("true");
  await app.press("label:Reset Protect this PC");
  expect(app.accessibility(toggle)?.checked).toBe("false");
});

test("background activity: a profile, rules of one's own, and back", async () => {
  const app = await page("maintenance");
  await choose(app, "Background activity", "Advanced");
  await app.waitFor("role:dialog[Background activity]");
  await app.press("role:dialog[Background activity] >> role:switch[Pause while on battery]");
  await app.press("role:button[Done]");
  await app.waitFor("Your own rules, based on Balanced.");
  await app.press("label:Reset Background activity");
  await app.waitUntil(() => !app.shows("Your own rules, based on Balanced."));
});

test("a server starts with its computer, says why it cannot, and is chosen for each of several", async () => {
  const one = await page("maintenance", { settings: { serviceFails: "Windows refused the task." } });
  await one.press("role:switch[Start the server with its computer]");
  await one.waitFor("Windows refused the task.");
  const none = await page("maintenance", { settings: { service: { state: "unavailable", problem: "The app starts this server over SSH when it needs it." } } });
  await none.waitFor("The app starts this server over SSH when it needs it.");
  const two = await page("maintenance", { settings: { servers: [server({}), server({}, { server: "Workshop" })] } });
  await two.press("role:switch[Start the server with its computer: Workshop]");
  await two.waitUntil(() => two.accessibility("role:switch[Start the server with its computer: Workshop]")?.checked === "true");
  expect(two.accessibility("role:switch[Start the server with its computer: This computer]")?.checked).toBe("false");
});

test("cleaning up shows what the last run did, and needs a rule", async () => {
  const app = await page("maintenance");
  await app.waitFor("Turn on a cleanup rule to use this.");
  await app.press("role:switch[Delete old rotated logs]");
  await app.press("role:button[Last run]");
  await app.waitFor("Removed. The thread was inactive for 30 days.");
  await app.press("role:button[Delete now]");
  await app.waitFor("0 removed, 1 kept");
});

// The recorder hears keys only with --target windows, so this one changes shortcuts through the menu.
test("keybindings: a command loses its keys, says so, and gets the default back", async () => {
  const app = await page("keybindings");
  await app.type("label:Search keybindings", "diff toggle");
  await app.press("role:button[More for Diff: Toggle Ctrl+D]");
  await app.press("role:menuitem[Unassign]");
  await app.waitUntil(() => !app.shows("role:button[Shortcut of Diff: Toggle: Ctrl+D. Change it]"));
  // Opened within a moment of the change, the menu still has its old lines.
  await app.wait(300);
  await app.press("role:button[More for Diff: Toggle]");
  await app.press("role:menuitem[Reset to default]");
  await app.waitFor("role:button[Shortcut of Diff: Toggle: Ctrl+D. Change it]");
});

test("keybindings: a refused change says why and leaves the shortcut", async () => {
  const app = await page("keybindings", { settings: { keybindingsFail: "keybindings.json cannot be read." } });
  await app.type("label:Search keybindings", "diff toggle");
  await app.press("role:button[More for Diff: Toggle Ctrl+D]");
  await app.press("role:menuitem[Unassign]");
  await app.waitFor("keybindings.json cannot be read.");
  await app.waitFor("role:button[Shortcut of Diff: Toggle: Ctrl+D. Change it]");
});
