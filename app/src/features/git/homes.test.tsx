import { expect, open, test, type App } from "nsh/test";

const row = "id:git-remote-summary";
const keep = "role:button[Keep feature/billing locally]";
const download = "role:button[Download large files]";
const once = "role:button[Download once]";

async function checkout(homes: string) {
  const app = await open("../../../App.tsx", {
    platform: "windows", width: 1280, height: 860, host: {},
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }) },
  });
  const chat = "role:button[Refactor the event queue]";
  await app.waitFor(chat, { timeout: 20_000 });
  await app.host.send("git", { homes });
  await app.press(chat);
  await app.waitFor("id:git", { timeout: 20_000 });
  return app;
}

async function close(app: App) {
  await app.press("role:button[Done]");
  await app.waitFor("id:git-remotes", { state: "gone" });
}

test("the Git menu reaches a plain checkout and saving a pair waits for an explicit comparison", async () => {
  const app = await checkout("plain");
  await app.press("role:button[Git action options]");
  await app.press("role:menuitem[Git remotes and large files]");
  await app.waitFor("Using Git defaults. Choose a primary before adding a mirror.");
  await close(app);
  expect(app.count(row)).toBe(0);
  await app.host.send("git", { homes: "unconfigured" });
  await app.waitFor(row);
  await app.press(row);
  await app.press("label:Primary");
  await app.press("role:option[gitea · git.harbor.test:3000]");
  // The closing primary list and the opening mirror list share the origin row.
  await app.waitFor("role:option[origin · github.com]", { state: "gone" });
  await app.press("label:Mirror");
  await app.press("role:option[origin · github.com]");
  await app.press("role:button[Save remotes]");
  await app.waitFor("Refresh to compare these remotes.");
  await app.waitFor("Vanish pushes to gitea. Git would push to origin.");
  await app.press("role:button[Refresh]");
  await app.waitFor("In sync");
  await app.press("role:button[Reset to Git defaults]");
  await app.waitFor("Using Git defaults. Choose a primary before adding a mirror.");
  expect(app.count("In sync")).toBe(0);
}, 180_000);

test("a mirror tip is kept on the named branch without changing the checked out branch", async () => {
  const app = await checkout("own");
  await app.waitFor(row);
  await app.press(row);
  await app.waitFor(keep);
  await app.waitFor("Last mirror error · The mirror rejected the last update.");
  await app.press(keep);
  await app.waitFor("label:Local branch name");
  await app.clear("label:Local branch name");
  await app.type("label:Local branch name", "billing-backup");
  await app.press("role:button[Create local branch]");
  await app.waitFor("Created local branch billing-backup");
  await app.host.send("git", { sent: true });
  await close(app);
  await app.waitFor("role:button[Branch: refactor/queue]");
  const commands = JSON.parse(app.storage()["fixture.git.sent"] ?? "[]") as { command: string; value: { cwd?: string } | null }[];
  const cwd = "C:/work/worktrees/harbor-api/refactor-queue";
  expect(commands.filter((step) => step.command === "compareMirror" && step.value?.cwd === cwd).length).toBe(1);
  expect(commands.find((step) => step.command === "rescueMirror")?.value).toMatchObject({
    cwd, mirror: "origin",
    branch: "feature/billing", oid: "a".repeat(40), local: "billing-backup",
  });
}, 180_000);

test("unknown history still offers recovery and a third host requires a separate download approval", async () => {
  const app = await checkout("unknown");
  await app.waitFor(row);
  await app.press(row);
  await app.waitFor(keep);
  await app.waitFor("Local history is incomplete.");
  await app.waitFor("2 large files missing · 12.5 MB");
  await app.press(download);
  await app.waitFor("text:Git LFS will request the missing files from https://assets.harbor.test/harbor-api/info/lfs. Allow this address for this download only?");
  await app.press("role:button[Cancel]");
  await app.waitFor(once, { state: "gone" });
  await app.press(download);
  await app.press(once);
  await app.waitFor("No large files missing");
  await app.waitFor(download, { state: "gone" });
  await app.host.send("git", { homes: "unavailable" });
  await app.waitFor("The mirror did not respond.");
  await app.waitFor(keep, { state: "gone" });
}, 180_000);
