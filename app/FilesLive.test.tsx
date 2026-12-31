// Files and diffs on a real connection: `node scripts/files-live.mjs <vanish program> <empty folder>`
// makes the repositories, starts the server with its replay provider and runs this file. A plain
// `nsh test` skips it.
import { expect, open, test, type App } from "nsh/test";
import { Live } from "vanish-native";

const LONG = { timeout: 30_000 };
const live = (name: string, body: () => Promise<void>) => (Live.fixtures() ? test.skip : test)(name, body, 240_000);

const start = async (title: string, settings: Record<string, unknown> = {}, storage: Record<string, string> = {}) => {
  const app = await open("./App.tsx", { platform: "windows", width: 1400, height: 860, network: "live", storage: { "vanish.settings": JSON.stringify({ introSeen: true, rightPanelWidth: 760, ...settings }), ...storage } });
  await app.waitFor(`role:button[${title}]`, LONG);
  await app.press(`role:button[${title}]`);
  await app.waitFor(`role:header[${title}]`, LONG);
  return app;
};
const PICKER = "role:dialog[File picker]";
const pick = async (app: App, name: string) => {
  await app.keyboard.press("ctrl+p");
  await app.waitFor(PICKER);
  await app.type(PICKER, name);
  await app.waitFor(`role:option[${name}]`, LONG);
  await app.waitUntil(() => !app.shows("label:Searching"), LONG);
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.shows(PICKER));
};
const goTo = async (app: App, name: string) => {
  await pick(app, name);
  await app.waitFor(`label:Contents of ${name.split("/").pop()}`, LONG);
};
const text = (app: App, name: string) => app.value(`label:Contents of ${name}`) ?? "";
const showTree = async (app: App) => {
  await app.press("label:Toggle right panel");
  await app.waitFor("Open a surface");
  await app.keyboard.press("f");
};
const showDiff = (app: App) => app.keyboard.press("ctrl+d");
const scope = async (app: App, now: string, ...path: string[]) => {
  await app.press(`role:button[Diff scope: ${now}]`);
  for (const line of path) {
    await app.waitFor(line, LONG);
    await app.press(line);
  }
};
const timed = async (what: string, body: () => Promise<unknown>) => {
  const began = Date.now();
  await body();
  console.log(`${what}: ${Date.now() - began} ms, at ${new Date().toISOString().slice(11, 21)}`);
};

live("the tree reads folders as they open, with what is ignored and changed", async () => {
  const app = await start("Work in harbor");
  await showTree(app);
  await app.waitFor("role:treeitem[src]", LONG);
  await app.waitFor("role:treeitem[dist]", LONG);
  await app.press("role:treeitem[src]");
  await app.waitFor("role:treeitem[deep]", LONG);
  await app.press("role:treeitem[deep]");
  await app.waitFor("role:treeitem[deep/only]", LONG);
  await app.waitFor("role:treeitem[inner.ts]", LONG);
  await app.press("role:treeitem[berths.ts]");
  await app.waitFor("label:Contents of berths.ts", LONG);
  expect(text(app, "berths.ts")).toContain("berthThirty");
});

live("what is typed reaches the disk, and rendered Markdown takes a finished task", async () => {
  const app = await start("Work in harbor");
  await goTo(app, "src/berths.ts");
  await app.type("label:Contents of berths.ts", "// Ahoy\n");
  await app.waitFor("label:berths.ts, not saved yet");
  await app.waitUntil(() => !app.shows("label:berths.ts, not saved yet"), LONG);
  await goTo(app, "README.md");
  await app.press("label:Show rendered markdown");
  await app.waitFor("What the board shows.");
  await app.press("role:checkbox >> nth=0");
  await app.waitFor("label:README.md, not saved yet", LONG);
  await app.waitUntil(() => !app.shows("label:README.md, not saved yet"), LONG);
  await app.press("label:Show markdown source");
  await app.waitUntil(() => text(app, "README.md").includes("- [x] Draw the map"), LONG);
});

live("a change of another program survives a conflicting edit and a restart", async () => {
  const app = await start("Work with an agent", { agentsOnQuit: "keep" });
  await goTo(app, "src/a.ts");
  await goTo(app, "signal.txt");
  await app.clear("label:Contents of signal.txt");
  await app.type("label:Contents of signal.txt", "disk ");
  await app.waitFor("role:button[Outside edit finished]", LONG);
  await app.press("role:tab[a.ts]");
  await app.type("label:Contents of a.ts", "// mine\n");
  const conflict = "The file changed on disk while you were editing. Saving replaces that change.";
  await app.waitFor(conflict, LONG);
  await app.quitRequest();
  await app.waitFor("role:button[Keep copies and quit]", LONG);
  await app.press("role:button[Keep copies and quit]");
  await app.waitUntil(() => app.quit(), LONG);
  const again = await start("Work with an agent", {}, app.storage());
  await goTo(again, "src/a.ts");
  await again.waitFor(conflict, LONG);
  expect(text(again, "a.ts")).toContain("// mine");
  await again.press("role:button[Load the file and drop my changes]");
  await again.waitUntil(() => text(again, "a.ts").startsWith("// another program was here"), LONG);
  expect(text(again, "a.ts")).not.toContain("// mine");
});

live("files are found by name and by content", async () => {
  const app = await start("Work in harbor");
  await goTo(app, "src/moon.ts");
  await app.keyboard.press("ctrl+shift+f");
  await app.type("role:dialog[Search file contents in harbor]", "needle");
  await app.waitFor("1 result in 1 file", LONG);
  await app.keyboard.press("enter");
  await app.waitFor("role:navigation[File path]", LONG);
});

live("an image, a table and a file of bytes", async () => {
  const app = await start("Work in harbor");
  await pick(app, "assets/logo.png");
  await app.waitFor("role:button[Fit image]", LONG);
  await pick(app, "data/tides.csv");
  await app.waitFor("station 0", LONG);
  await pick(app, "data/raw.bin");
  await app.waitFor("No preview for this file", LONG);
});

live("an archive, a database, a notebook, a diagram, a font and a sound", async () => {
  const app = await start("Work in harbor");
  await pick(app, "more/release.zip");
  await app.waitFor("notes.txt", LONG);
  await pick(app, "more/private.zip");
  await app.waitFor("label:File password", LONG);
  await app.type("label:File password", "harbor");
  await app.keyboard.press("enter");
  await app.waitFor("Archive contents", LONG);
  await pick(app, "more/harbor.sqlite");
  await app.waitFor("Berth 1", LONG);
  await pick(app, "more/tides.ipynb");
  await app.waitFor("raw · 3", LONG);
  await pick(app, "docs/arrival.mmd");
  await app.waitFor("role:button[Fit image]", LONG);
  await pick(app, "more/letters.ttf");
  await app.waitFor("Font preview", LONG);
  await pick(app, "more/horn.wav");
  await app.waitFor("text:/0:00 . \\d:\\d\\d/", LONG);
});

live("a branch, what is not committed, a commit", async () => {
  const app = await start("Work in harbor");
  await showDiff(app);
  await app.waitFor("label:Expand src/tides.ts", LONG);
  await app.waitFor("label:Expand src/moon.ts");
  await app.press("label:Expand src/moon.ts");
  await app.waitFor("export const needle = 28;", LONG);
  await scope(app, "Changes", "Uncommitted");
  await app.waitFor("label:Diff scope: Uncommitted");
  await app.waitUntil(() => app.shows("docs/new.md") && !app.shows("src/moon.ts"), LONG);
  await scope(app, "Uncommitted", "Commits", "Count the days of the moon");
  await app.waitUntil(() => app.shows("src/moon.ts") && !app.shows("docs/new.md"), LONG);
});

live("a turn has its own changes, and one that changed much opens them", async () => {
  const app = await start("Work with an agent", { proactivePanelsEnabled: true });
  await showDiff(app);
  await app.waitFor("role:button[Diff scope: Changes]", LONG);
  await scope(app, "Changes", "Latest turn");
  await app.waitFor("src/c.ts", LONG);
  await app.keyboard.press("ctrl+d");
  await goTo(app, "signal.txt");
  await app.clear("label:Contents of signal.txt");
  await app.type("label:Contents of signal.txt", "run ");
  await app.waitUntil(() => app.shows("src/e.ts") && !app.shows("src/c.ts"), { timeout: 60_000 });
});

live("a file that came with a message, and a file of another project", async () => {
  const app = await start("Work with an agent");
  await app.press("role:button[Preview queue.log]");
  await app.waitUntil(() => text(app, "queue.log").includes("job 118 failed"), LONG);
  await app.press("role:link[Open moon.ts]");
  await app.waitUntil(() => text(app, "moon.ts").includes("needle"), LONG);
});

live("a folder without a repository", async () => {
  const app = await start("Work in a plain folder");
  await showDiff(app);
  await app.waitFor("Turn diffs are unavailable because this project is not a git repository.", LONG);
});

live("500 files and 50,000 lines", async () => {
  const app = await start("Work in many files");
  await timed("open", async () => {
    await app.keyboard.press("ctrl+d");
    await app.waitFor("label:Expand src/part0/file0.ts", LONG);
  });
  await timed("all files", async () => {
    await app.press("label:Expand all files");
    await app.waitFor("text:/f0x59 =/", LONG);
  });
  await timed("one file", async () => {
    await app.press("label:Collapse src/part0/file0.ts");
    await app.waitFor("label:Expand src/part0/file0.ts", LONG);
  });
  await timed("side by side", async () => {
    await app.press("label:Split diff view");
    expect(app.accessibility("label:Split diff view")?.selected).toBe(true);
  });
  await timed("tree", async () => {
    await app.press("label:Show file tree");
    await app.waitFor("role:treeitem[part0]", LONG);
  });
  await timed("find in every file", async () => {
    await app.keyboard.press("ctrl+f");
    await app.waitFor("label:Find", LONG);
    await app.type("label:Find", "value + 59 + 1");
    await app.waitFor("500 results", LONG);
  });
});

live("a file of 1 MB takes typing, one of 10 MB opens", async () => {
  const app = await start("Work in harbor");
  await timed("1 MB", () => goTo(app, "src/large.ts"));
  await timed("20 letters", () => app.type("label:Contents of large.ts", "// twenty letters here"));
  await timed("saved", () => app.waitUntil(() => !app.shows("label:large.ts, not saved yet"), LONG));
  await timed("10 MB, its start", () => goTo(app, "logs.txt"));
  await timed("10 MB, all of it", () => app.waitUntil(() => text(app, "logs.txt").length > 5_000_000, LONG));
  const size = text(app, "logs.txt").length;
  expect(text(app, "logs.txt").trimEnd().endsWith("line 120000")).toBe(true);
  await app.press("role:button[Work with an agent]");
  await app.waitFor("role:header[Work with an agent]", LONG);
  await goTo(app, "signal.txt");
  await app.clear("label:Contents of signal.txt");
  await app.type("label:Contents of signal.txt", "tail ");
  await app.waitFor("role:button[Last line changed]", LONG);
  await app.press("role:button[Work in harbor]");
  await app.waitFor("label:Contents of logs.txt", LONG);
  if (app.shows("label:Show file explorer")) await app.press("label:Show file explorer");
  await app.waitFor("label:Refresh workspace files", LONG);
  await app.press("label:Refresh workspace files");
  await app.waitUntil(() => text(app, "logs.txt").trimEnd().endsWith("line 120001"), LONG);
  expect(text(app, "logs.txt").length).toBe(size);
});
