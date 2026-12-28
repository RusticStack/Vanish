// The diff panel with the invented repository "harbor-api": comparing with some of its branches
// fails or finds nothing.
import { expect, open, test } from "nsh/test";

const WORKER = "src/queue/worker.ts";
const LIMIT = "      const limit = AbortSignal.timeout(this.options.timeoutMs);";

const start = async (settings: Record<string, unknown> = {}, thread = "Refactor the event queue") => {
  const app = await open("../../../App.tsx", {
    platform: "windows",
    width: 1280,
    height: 800,
    host: {},
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, rightPanelWidth: 640, ...settings }) },
  });
  await app.waitFor("What should we build in harbor-api?");
  await app.press(`role:button[${thread}]`);
  await app.keyboard.press("ctrl+d");
  return app;
};
type App = Awaited<ReturnType<typeof start>>;

const unfold = async (app: App, path: string) => {
  // New files are read last, and the headers are made anew then.
  await app.waitFor("label:Expand src/queue/retry.ts");
  await app.waitFor(`label:Expand ${path}`);
  await app.press(`label:Expand ${path}`);
  await app.waitFor(`label:Collapse ${path}`);
};
const compareWith = async (app: App, base: string) => {
  await app.press("label:Change comparison target. Currently main");
  await app.waitFor(`role:button[${base}]`);
  await app.press(`role:button[${base}]`);
};
const pick = async (app: App, ...path: string[]) => {
  await app.press("role:button[Diff scope: Changes]");
  for (const line of path) {
    await app.waitFor(line);
    await app.press(line);
  }
};

const find = async (app: App) => {
  await app.press("label:Copy file path >> nth=0");
  // The press gives the panel the keyboard one frame later.
  await app.wait(50);
  await app.keyboard.press("ctrl+f");
  await app.waitFor("label:Find");
};

test("files start folded, unfold one by one and all at once", async () => {
  const app = await start();
  await unfold(app, WORKER);
  await app.waitFor(LIMIT);
  await app.press("label:Collapse all files");
  await app.waitUntil(() => !app.shows(LIMIT));
  await app.press("label:Expand all files");
  await app.waitFor("label:Collapse docs/notes.md");
});

test("the panel comes back as it was left", async () => {
  const app = await start();
  await unfold(app, WORKER);
  await app.keyboard.press("ctrl+d");
  await app.waitUntil(() => !app.shows("label:Diff scope: Changes"));
  await app.keyboard.press("ctrl+d");
  await app.waitFor(`label:Collapse ${WORKER}`);
});

test("another scope is remembered for the chat and as the start of others", async () => {
  const app = await start();
  await app.waitFor(`label:Expand ${WORKER}`);
  await pick(app, "Uncommitted");
  await app.waitFor("label:Diff scope: Uncommitted");
  await app.waitUntil(() => !app.shows(WORKER) && app.shows("src/routes/berths.ts"));
  expect(JSON.parse(app.storage()["vanish.diff"]!)).toMatchObject({ scope: "uncommitted" });
});

test("a turn and a commit show their own changes", async () => {
  const app = await start();
  await app.waitFor(`label:Expand ${WORKER}`);
  await pick(app, "Turn", "Turn 1");
  await app.waitFor("label:Diff scope: Turn 1");
  await app.waitUntil(() => app.shows("src/queue/retry.ts") && !app.shows(WORKER));
});

test("what the server refuses is said, and can be tried again", async () => {
  const app = await start();
  await app.waitFor(`label:Expand ${WORKER}`);
  await compareWith(app, "fix/upload-timeout");
  await app.waitFor("text:fatal: bad revision 'fix/upload-timeout'");
  expect(app.shows("role:button[Retry]")).toBe(true);
});

test("no changes, and no repository", async () => {
  const app = await start();
  await app.waitFor(`label:Expand ${WORKER}`);
  await compareWith(app, "feature/health-check");
  await app.waitFor("No net changes in this selection.");
  await app.press("role:button[Settled]");
  await app.press("role:button[Ideas for the release notes]");
  await app.keyboard.press("ctrl+d");
  await app.waitFor("Turn diffs are unavailable because this project is not a git repository.");
});

test("a comment on lines goes to the composer and back", async () => {
  const app = await start();
  await unfold(app, WORKER);
  await app.press("15");
  await app.waitFor("label:Comment on these lines");
  await app.press("label:Comment on these lines");
  await app.waitFor("label:Comment on lines +15");
  await app.type("label:Comment on lines +15", "Is that long enough?");
  await app.keyboard.press("ctrl+enter");
  await app.waitFor("worker.ts L15");
  expect(app.shows("Is that long enough?")).toBe(true);
  await app.press("label:Delete comment");
  await app.waitUntil(() => !app.shows("worker.ts L15"));
});

test("lines that are dragged over get one comment", async () => {
  const app = await start();
  await unfold(app, WORKER);
  await app.drag("15 >> nth=1", { y: 40 });
  await app.waitFor("role:button[Quote]");
  expect(app.count("label:Comment on these lines")).toBe(0);
  // Other lines do not take the place of the ones it is about.
  const field = "label:New comment";
  await app.type(field, "Too many");
  await app.drag("8 >> nth=0", { y: 40 });
  expect(app.value(field)).toBe("Too many");
  await app.press("role:button[Quote]");
  await app.waitUntil(() => app.texts().some((text) => /^worker\.ts L\d+ to L\d+$/.test(text)));
});

test("hidden tests leave the totals and the tree", async () => {
  const app = await start();
  await app.waitFor("tests/queue.test.ts");
  await app.press("label:Hide test files");
  await app.waitUntil(() => !app.shows("tests/queue.test.ts"));
  expect(app.shows("+32")).toBe(true);
});

test("text is found in folded files too", async () => {
  const app = await start();
  await app.waitFor(`label:Expand ${WORKER}`);
  await find(app);
  await app.type("label:Find", "MAX_ATTEMPTS");
  await app.waitFor("3 results");
  await app.keyboard.press("enter");
  await app.waitFor("1 of 3");
  await app.waitFor("label:Collapse src/queue/retry.ts");
  await app.keyboard.press("shift+enter");
  await app.waitFor("3 of 3");
  await app.keyboard.press("enter");
  await app.waitFor("1 of 3");
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("label:Find"));
});

test("the lines between the changes open, and the whole file", async () => {
  const app = await start();
  await unfold(app, WORKER);
  await app.waitFor("label:Show 2 unmodified lines");
  await app.press("label:Show 2 unmodified lines");
  await app.waitFor("  #stopped = false;");
  await app.hover(`role:link[Open ${WORKER}]`);
  await app.press("role:button[Whole file]");
  await app.waitFor("  /** Waits for the jobs that run and takes no new ones. */");
  await app.press("role:button[Changes only]");
  await app.waitUntil(() => !app.shows("  /** Waits for the jobs that run and takes no new ones. */"));
});

test("the diff stays as it is while the tree comes and goes", async () => {
  const app = await start();
  await app.waitFor(`label:Expand ${WORKER}`);
  await find(app);
  await app.type("label:Find", "MAX_ATTEMPTS");
  await app.waitFor("3 results");
  await app.press("label:Show file tree");
  await app.waitFor("label:Hide file tree");
  expect(app.shows("3 results")).toBe(true);
  await app.press("label:Hide file tree");
  await app.waitFor("label:Show file tree");
  expect(app.shows("3 results")).toBe(true);
});

test("the tree unfolds a file and brings it up", async () => {
  const app = await start();
  await app.waitFor(`label:Expand ${WORKER}`);
  await app.press("label:Show file tree");
  await app.waitFor("worker.ts");
  await app.press("worker.ts");
  await app.waitFor(`label:Collapse ${WORKER}`);
});

test("another repository of the project is compared by itself", async () => {
  const app = await start();
  await app.waitFor("role:button[Diff scope: Changes]");
  const web = "C:/work/harbor-api/web";
  const files = [{ path: "a.ts", insertions: 5, deletions: 2 }];
  await app.host.send("git", {
    repositories: [{ server: "local", folder: web, repository: true, branch: "main", defaultBranch: "main", origin: true, upstream: true, ahead: 0, behind: 0, files, insertions: 5, deletions: 2, branches: [{ name: "main", remote: false }] }],
    projects: [{ server: "local", project: "harbor", folder: "C:/work/harbor-api", repositories: [{ name: "web", path: web }], worktreeByDefault: false, fromOriginByDefault: true, commands: [] }],
  });
  await app.waitFor("role:button[Repository: harbor-api]");
  await compareWith(app, "release/2.4");
  await app.press("role:button[Repository: harbor-api]");
  await app.press("role:menuitemcheckbox[web]");
  await app.waitFor("role:button[Repository: web]");
  // The branch it was compared with is one of the other repository.
  await app.waitFor("label:Change comparison target. Currently main");
});
