import type { GitSample, SampleRepository } from "vanish-native";
import { expect, open, test as run, type App } from "nsh/test";

/** Opening the app takes long on a busy PC. */
const test = (name: string, body: () => Promise<void>) => run(name, body, 180_000);

const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const HARBOR = "C:/work/harbor-api";
const QUEUE = "C:/work/worktrees/harbor-api/refactor-queue";
const LANTERN = "C:/work/paper-lantern";
const SLOW = { timeout: 20_000 };

const start = () => open("../../../App.tsx", { platform: "windows", width: 1280, height: 860, storage: settled, host: {} });
/** The app with one of the invented chats open, and the card over it. */
async function chat(title: string) {
  const app = await start();
  await app.waitFor(`role:button[${title}]`, SLOW);
  await app.press(`role:button[${title}]`);
  await app.waitFor("id:git", SLOW);
  return app;
}
const queue = "Refactor the event queue";
const docs = "Write the setup guide";
const flaky = "Fix the flaky upload test";
const seed = "Seed the database with sample orchards";

const sample = (app: App, change: GitSample) => app.host.send("git", change);
const lantern = (rest: Partial<SampleRepository>): GitSample => ({
  repositories: [{ server: "local", folder: LANTERN, repository: true, branch: "main", defaultBranch: "main", origin: true, upstream: true, ahead: 0, behind: 0, files: [], insertions: 0, deletions: 0, branches: [{ name: "main", remote: false }], ...rest }],
});
interface Command {
  command: string;
  value: unknown;
}
/** The commands that went to the server since the last call. */
async function sent(app: App): Promise<Command[]> {
  await sample(app, { sent: true } as GitSample);
  await app.wait(20);
  const all = JSON.parse(app.storage()["fixture.git.sent"] ?? "[]") as Command[];
  return all.filter((item) => item.command !== "refresh");
}
const reason = (app: App, selector: string) => app.accessibility(selector)?.description;

test("the card offers the next step of each state and says why there is none", async () => {
  const app = await chat(docs);
  const action = async (name: string) => {
    const selector = `role:button[${name}]`;
    await app.waitFor(selector);
    return app.enabled(selector) ? "on" : reason(app, selector);
  };
  expect(await action("Push")).toBe("on");
  await sample(app, lantern({ behind: 2 }));
  expect(await action("Pull")).toBe("on");
  await sample(app, lantern({ ahead: 1, behind: 2 }));
  expect(await action("Sync ref")).toBe("Branch has diverged from upstream. Rebase/merge first.");
  await sample(app, lantern({}));
  expect(await action("Commit")).toBe("Branch is up to date. No action needed.");
  await sample(app, lantern({ files: [{ path: "a.ts", insertions: 3, deletions: 1 }] }));
  expect(await action("Commit & push")).toBe("on");
  await app.waitFor("label:Changes, Uncommitted, 3 additions, 1 deletions");
  await sample(app, lantern({ comparedWith: "main", branch: "guide", insertions: 9, deletions: 0 }));
  await app.waitFor("label:Changes, vs main, 9 additions, 0 deletions");
  await sample(app, lantern({ branch: null }));
  expect(await action("Commit")).toBe("Create and checkout a ref before pushing.");
  await app.press("role:button[Git action options]");
  await app.waitFor("Detached HEAD: create and check out a branch to enable push.");
  await app.keyboard.press("escape");
  await sample(app, { ...lantern({ ahead: 1 }), away: true });
  expect(await action("Commit")).toBe("Not connected.");
});

test("a status that is not read yet, or cannot be read, does not hide the card's rows", async () => {
  const app = await chat(docs);
  await sample(app, { unread: true });
  await app.waitFor("label:Loading totals");
  await sample(app, { unread: false, statusError: "fatal: bad object HEAD" });
  await app.waitFor("label:Loading totals", { state: "gone" });
  await app.press("role:button[Git action options]");
  await app.waitFor("text:fatal: bad object HEAD");
});

test("a repository without a remote commits and cannot push", async () => {
  const app = await chat(seed);
  await app.press("role:button[Git action options]");
  await app.waitFor("role:menuitem[Push]");
  expect(app.enabled("role:menuitem[Commit]")).toBe(true);
  expect(reason(app, "role:menuitem[Push]")).toBe('Add an "origin" remote before pushing.');
});

test("a commit takes the chosen files and the typed message", async () => {
  const app = await chat(queue);
  await app.press("role:button[Git action options]");
  await app.press("role:menuitem[Commit]");
  await app.waitFor("Commit changes");
  await app.press("role:button[Edit]");
  await app.press("label:Include docs/notes.md");
  await app.press("label:Include src/routes/berths.ts");
  expect(app.count("Excluded")).toBe(2);
  await app.type("label:Commit message", "Retry failed jobs");
  await app.press("role:button[Commit]");
  await app.waitFor("Committed 3f9c2ab");
  await app.waitFor("Retry failed jobs");
  const [run] = await sent(app);
  expect(run!.value).toMatchObject({ action: "commit", message: "Retry failed jobs", newBranch: false, files: ["src/routes/vessels.ts"] });
  await app.waitFor("label:Changes, Uncommitted, 7 additions, 1 deletions");
});

test("the file with the focus keeps it while files are chosen by keyboard", async () => {
  const app = await chat(queue);
  await app.press("role:button[Git action options]");
  await app.press("role:menuitem[Commit]");
  await app.press("role:button[Edit]");
  // The message has the focus; the last file is the control before it.
  await app.type("label:Commit message", "Retry");
  await app.keyboard.press("shift+tab");
  const checked = () => app.accessibility("label:Include src/routes/vessels.ts")?.checked;
  await app.keyboard.press("space");
  expect(checked()).toBe("false");
  await app.keyboard.press("space");
  expect(checked()).toBe("true");
});

test("a failed commit keeps the message, an empty one is written from the changes", async () => {
  const app = await chat(queue);
  const dialog = async () => {
    await app.press("role:button[Git action options]");
    await app.press("role:menuitem[Commit]");
    await app.waitFor("Commit changes");
  };
  await dialog();
  await app.type("label:Commit message", "Retry failed jobs");
  await sample(app, { fail: "The pre-commit hook failed. (exit 1)" });
  await app.press("role:button[Commit]");
  await app.waitFor("Action failed");
  await app.waitFor("The pre-commit hook failed. (exit 1)");
  await dialog();
  expect(app.value("label:Commit message")).toBe("Retry failed jobs");
  await app.clear("label:Commit message");
  await app.press("role:button[Commit on new branch]");
  await app.waitFor("Committed 3f9c2ab");
  await app.waitFor("role:button[Branch: feature/update]");
  const runs = await sent(app);
  expect(runs[1]!.value).toMatchObject({ message: null, newBranch: true, files: null });
});

test("pushing to the default branch is asked first", async () => {
  const app = await chat(docs);
  await app.press("role:button[Push]");
  await app.waitFor("Push to default ref?");
  expect(app.enabled("role:button[Check out feature branch & continue]")).toBe(false);
  await app.press("role:button[Abort]");
  await app.waitFor("Push to default ref?", { state: "gone" });
  expect(await sent(app)).toEqual([]);
  await app.press("role:button[Push]");
  await app.press("role:button[Push to main]");
  await app.waitFor("Pushed to origin/main");
  await sample(app, lantern({ files: [{ path: "a.ts", insertions: 3, deletions: 1 }] }));
  await app.waitFor("role:button[Commit & push]", SLOW);
  await app.press("role:button[Commit & push]");
  await app.press("role:button[Check out feature branch & continue]");
  await app.waitFor("Pushed 3f9c2ab to origin/feature/update");
  const runs = await sent(app);
  expect(runs.map((item) => (item.value as { newBranch: boolean }).newBranch)).toEqual([false, true]);
});

test("canceling an LFS upload stops the new branch, commit and push", async () => {
  const app = await chat(docs);
  const upload = "https://uploads.example.test/lantern/info/lfs";
  await sample(app, { ...lantern({ files: [{ path: "picture.png", insertions: 1, deletions: 0 }] }), upload });
  const start = async () => {
    await app.waitFor("role:button[Commit & push]");
    await app.press("role:button[Commit & push]");
    await app.press("role:button[Check out feature branch & continue]");
    await app.waitFor("Upload Git LFS files here?");
    await app.waitFor(`text:${upload}`);
  };
  await start();
  await app.press("role:button[Cancel]");
  await app.waitFor("id:git-upload", { state: "gone" });
  expect(app.shows("role:button[Branch: main]")).toBe(true);
  expect(app.shows("role:button[Commit & push]")).toBe(true);
  await start();
  await app.press("role:button[Allow this push]");
  await app.waitFor("Pushed 3f9c2ab to origin/feature/update");
});

test("a menu push reviews the destination again after a failure", async () => {
  const app = await chat(docs);
  const push = async (upload: string) => {
    await sample(app, { upload });
    await app.press("role:button[Git action options]");
    await app.press("role:menuitem[Push]");
    await app.press("role:button[Push to main]");
    await app.waitFor(`text:${upload}`);
  };
  await sample(app, { fail: "The remote refused the push." });
  await push("https://first.example.test/large-files");
  await app.press("role:button[Allow this push]");
  await app.waitFor("The remote refused the push.");
  await push("https://second.example.test/large-files");
  await app.keyboard.press("escape");
  await app.waitFor("id:git-upload", { state: "gone" });
  expect(app.shows("role:button[Push]")).toBe(true);
});

test("an LFS confirmation cannot follow a checkout to a different branch", async () => {
  const app = await chat(docs);
  await sample(app, { upload: "https://uploads.example.test/lfs" });
  await app.press("role:button[Push]");
  await app.press("role:button[Push to main]");
  await app.waitFor("Upload Git LFS files here?");
  await sample(app, lantern({ branch: "guide", ahead: 1 }));
  await app.press("role:button[Allow this push]");
  await app.waitFor("The checkout changed. Review the push again.");
  expect(app.shows("role:button[Push]")).toBe(true);
});

test("a running push says what it does and can be cancelled", async () => {
  const app = await chat(queue);
  await sample(app, { pauseAt: "Pushing" });
  await app.press("role:button[Commit & push]");
  await app.waitFor("Pushing...");
  await app.press("role:button[Cancel]");
  await app.waitFor("role:button[Commit & push]");
  expect(app.count("Action failed")).toBe(0);
});

test("a hook shows its last line while it runs", async () => {
  const app = await chat(queue);
  await sample(app, { pauseAt: "Committing", pauseOutput: "42 files checked" });
  await app.press("role:button[Commit & push]");
  await app.waitFor("Running pre-commit...");
  await app.waitFor("42 files checked");
  await sample(app, { pauseAt: "" });
  await app.waitFor("text:/^Pushed 3f9c2ab/");
});

test("a pull that fails says why", async () => {
  const app = await chat(docs);
  await sample(app, { ...lantern({ behind: 2 }), fail: "The remote cannot be reached. (network)" });
  await app.press("role:button[Pull]");
  await app.waitFor("Pull failed");
  await app.waitFor("The remote cannot be reached. (network)");
  await app.press("role:button[Pull]");
  await app.waitFor("Updated main from origin/main");
});

test("a folder without Git gets a repository", async () => {
  const app = await chat(docs);
  await sample(app, lantern({ repository: false, branch: null }));
  await app.waitFor("role:button[Initialize Git]");
  expect(app.count("label:Changes")).toBe(0);
  await app.press("role:button[Initialize Git]");
  await app.waitFor("role:button[Branch: main]");
  expect(await sent(app)).toEqual([{ command: "init", value: LANTERN }]);
});

test("a branch is found, checked out and made by keyboard", async () => {
  const app = await chat(queue);
  await app.press("role:button[Branch: refactor/queue]");
  await app.waitFor("Showing 100 of 136 refs");
  await app.type("label:Search refs", "new bill");
  await app.waitFor("label:origin/feature/new-billing, remote");
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Branch: feature/new-billing]");
  // The first popup is still fading out.
  await app.waitFor("label:Search refs", { state: "gone" });
  await app.press("role:button[Branch: feature/new-billing]");
  await app.type("label:Search refs", "try again");
  await app.waitFor('Create new ref "try-again"');
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Branch: try-again]");
  expect(await sent(app)).toEqual([
    { command: "pickBranch", value: { name: "origin/feature/new-billing", folder: QUEUE } },
    { command: "createBranch", value: { name: "try-again", folder: QUEUE } },
  ]);
});

test("a branch that cannot be checked out stays as it was", async () => {
  const app = await chat(queue);
  await sample(app, { fail: "Your changes to src/routes/berths.ts would be lost." });
  await app.press("role:button[Branch: refactor/queue]");
  await app.press("label:release/2.4");
  await app.waitFor("Failed to switch ref.");
  await app.waitFor("Your changes to src/routes/berths.ts would be lost.");
  await app.waitFor("role:button[Branch: refactor/queue]");
});

test("a running chat does not move to another worktree", async () => {
  const app = await chat(flaky);
  await app.press("role:button[Branch: main]");
  await app.waitFor("Stop the current turn to switch worktrees.");
  expect(app.enabled("label:refactor/queue, worktree")).toBe(false);
  expect(app.enabled("label:release/2.4")).toBe(true);
});

test("a new chat chooses where it works", async () => {
  const app = await start();
  await app.waitFor(`role:button[${queue}]`, SLOW);
  await app.keyboard.press("mod+n");
  await app.waitFor("New thread in");
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Workspace: Current checkout]", SLOW);
  // The card beside the new chat has the same choices: these are the composer's.
  await app.waitFor("id:workspace", SLOW);
  await app.press("id:workspace");
  await app.press("label:New worktree");
  await app.waitFor("role:button[Branch: From main (remote)]");
  await app.press("id:branch");
  await app.press("label:release/2.4");
  await app.waitFor("role:button[Branch: From release/2.4 (remote)]");
  await app.press("id:branch");
  await app.press("label:Start worktree from remote");
  await app.keyboard.press("escape");
  await app.waitFor("role:button[Branch: From release/2.4]");
  await app.press("id:workspace");
  await app.press("label:Previous worktree, refactor/queue");
  await app.waitFor("role:button[Workspace: Current worktree]");
  await app.waitFor("role:button[Branch: refactor/queue]");
  expect(await sent(app)).toEqual([]);
});

test("a project with several repositories chooses which get a worktree", async () => {
  const app = await start();
  await app.waitFor(`role:button[${queue}]`, SLOW);
  const repositories = ["api", "web", "docs"].map((name) => ({ name, path: `${HARBOR}/${name}` }));
  repositories.push({ name: "ui", path: `${HARBOR}/libs/ui` });
  await sample(app, { projects: [{ server: "local", project: "harbor", folder: HARBOR, repositories, worktreeByDefault: true, fromOriginByDefault: true, commands: [] }] });
  await app.keyboard.press("mod+n");
  await app.waitFor("New thread in");
  await app.keyboard.press("enter");
  await app.waitFor("role:button[Repositories in the new worktree: All repositories]", SLOW);
  await app.press("role:button[Repositories in the new worktree: All repositories]");
  // Only the one whose name does not say where it lies.
  await app.waitFor("libs/ui");
  expect(app.count("web")).toBe(1);
  await app.press("label:web");
  await app.waitFor("role:button[Repositories in the new worktree: 3 repositories]");
  await app.press("role:button[Select none]");
  await app.waitFor("role:button[Repositories in the new worktree: No repositories]");
  expect(app.enabled("role:button[Select none]")).toBe(false);
  // The project's folder has a branch of its own to start from.
  expect(app.count("label:Base branch")).toBe(0);
  // New invented data forgets the project's repositories for a moment, which takes an open list away.
  await app.keyboard.press("Escape");
  await sample(app, lantern({ folder: HARBOR, repository: false, branch: null }));
  await app.waitFor("Each repository starts from its own default branch");
  await app.press("role:button[Repositories in the new worktree: No repositories]");
  await app.waitFor("label:Base branch");
  await app.type("label:Base branch", "develop");
  await app.waitFor("Repositories start from develop where they have it");
});

test("coming back to the window has everything looked at again", async () => {
  const app = await chat(docs);
  await sent(app);
  await app.setLifecycle("inactive");
  await app.setLifecycle("active");
  await app.wait(400);
  expect(await sent(app)).toEqual([{ command: "lookAgain", value: null }]);
});

test("the other repositories of a project come with their own actions", async () => {
  const app = await chat(flaky);
  const made = (name: string, files: SampleRepository["files"]): SampleRepository => ({ ...lantern({}).repositories![0]!, folder: `${HARBOR}/${name}`, files });
  await sample(app, {
    repositories: [made("web", [{ path: "a.ts", insertions: 5, deletions: 2 }]), made("docs", [])],
    projects: [{ server: "local", project: "harbor", folder: HARBOR, repositories: ["web", "docs"].map((name) => ({ name, path: `${HARBOR}/${name}` })), worktreeByDefault: false, fromOriginByDefault: true, commands: [] }],
  });
  await app.press("role:button[web, main]");
  await app.waitFor("label:Git actions for web");
  await app.press("role:button[Other repositories...]");
  await app.press("role:menuitem[docs]");
  await app.waitFor("role:button[Remove from this thread]");
  await app.press("role:button[Remove from this thread]");
  await app.waitFor("role:button[docs, main]", { state: "gone" });
  // A chat in a worktree of one repository reaches the others only where it changed them.
  await app.press(`role:button[${queue}]`);
  await app.waitFor("role:button[Branch: refactor/queue]");
  await app.waitFor("role:button[web, main]");
  await app.waitFor("role:button[Other repositories...]", { state: "gone" });
});

const scene = () => open("../../../GitScene.tsx", { platform: "windows", width: 900, height: 860, storage: settled, host: {} });
const moved = { chats: [{ server: "local", thread: "flaky", project: "harbor", branch: "release/2.4", running: false, ran: true, updatedAt: 1 }] };

test("a new chat shows the checkout that is chosen for it", async () => {
  const app = await scene();
  const harbor = { server: "local", folder: HARBOR, repository: true, branch: "main", defaultBranch: "main", origin: true, upstream: true, ahead: 0, behind: 0, files: [], insertions: 0, deletions: 0, branches: [{ name: "main", remote: false }] };
  await sample(app, { repositories: [harbor] });
  await app.waitFor("role:button[Branch: main]");
  await app.waitFor("id:changes", { state: "gone" });
  // Nothing was ever pushed: the changes are counted from the start, and there is nothing to press.
  await sample(app, { repositories: [{ ...harbor, origin: false, upstream: false }] });
  await app.waitFor("label:Changes, Uncommitted, 0 additions, 0 deletions");
  expect(app.count("id:git-action")).toBe(0);
  await sample(app, { repositories: [{ ...harbor, files: [{ path: "a.ts", insertions: 3, deletions: 1 }] }] });
  await app.waitFor("label:Changes, Uncommitted, 3 additions, 1 deletions");
  await app.waitFor("role:button[Commit & push]");
  await app.press("role:button[Workspace: Current checkout]");
  await app.press("label:Previous worktree, refactor/queue");
  await app.waitFor("role:button[Branch: refactor/queue]");
});

test("a chat whose folder changed its branch can go back", async () => {
  const app = await scene();
  await sample(app, moved);
  await app.wait(50);
  expect(app.count("id:branch-notice")).toBe(0);
  await app.type("label:Message", "Go on");
  await app.waitFor("Branch changed from");
  await app.press("role:button[Restore branch]");
  await app.waitFor("Branch changed from", { state: "gone" });
  await sample(app, { chats: [{ ...moved.chats[0]!, branch: "fix/upload-timeout" }] });
  await app.press("role:button[Dismiss branch change notice]");
  await app.waitFor("Branch changed from", { state: "gone" });
});

test("a project's worktree commands need an answer before they run", async () => {
  const app = await scene();
  const project = { server: "local", project: "harbor", folder: HARBOR, repositories: [], worktreeByDefault: false, fromOriginByDefault: true };
  await sample(app, { projects: [{ ...project, commands: [{ kind: "create", command: "pnpm install", approved: false }] }] });
  await app.press("role:button[Send]");
  await app.waitFor("Let this project run its worktree commands?");
  await app.waitFor("pnpm install");
  await app.press("role:button[Cancel]");
  await app.waitFor("Not sent");
  await app.press("role:button[Send]");
  await app.press("role:button[Approve and continue]");
  await app.waitFor("Sent");
  await app.press("role:button[Send]");
  await app.wait(50);
  expect(app.count("Let this project run its worktree commands?")).toBe(0);
});

test("the last chat of a worktree asks what becomes of it", async () => {
  const app = await scene();
  await app.press("role:button[Delete chat]");
  await app.waitFor("Delete the worktree too?");
  // Escape and Cancel delete neither the worktree nor the chat.
  await app.keyboard.press("escape");
  await app.waitFor("Still there");
  await app.waitFor("id:left-worktree", { state: "gone" });
  await app.press("role:button[Delete chat]");
  await app.press("role:button[Keep worktree]");
  await app.waitFor("Deleted");
  expect(await sent(app)).toEqual([]);
  await sample(app, { statusError: "fatal: index file corrupt" });
  await app.press("role:button[Delete chat]");
  await app.waitFor("text:refactor-queue: could not be checked (fatal: index file corrupt)");
  await app.press("role:button[Delete worktree]");
  await app.wait(50);
  expect(await sent(app)).toEqual([{ command: "removeWorktree", value: QUEUE }]);
});
