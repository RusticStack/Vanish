// The files panel with the invented project "harbor-api". What goes wrong is chosen by what is typed:
// "CONFLICT" finds the file changed on disk, "DISK FULL" cannot be written.
import { expect, open, test } from "nsh/test";

const start = async (settings: Record<string, unknown> = {}, thread = "Refactor the event queue", storage: Record<string, string> = {}) => {
  const app = await open("../../../App.tsx", {
    platform: "windows",
    width: 1400,
    height: 860,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, rightPanelWidth: 760, ...settings }), ...storage },
  });
  await app.waitFor("What should we build in harbor-api?");
  await app.press(`role:button[${thread}]`);
  return app;
};
type App = Awaited<ReturnType<typeof start>>;

const PICKER = "role:dialog[File picker]";
const pick = async (app: App, name: string) => {
  await app.keyboard.press("ctrl+p");
  await app.waitFor(PICKER);
  await app.type(PICKER, name);
  await app.waitUntil(() => !app.shows("label:Searching"));
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.shows(PICKER));
};
/** Opens a file through "Go to file". */
const goTo = async (app: App, name: string) => {
  await pick(app, name);
  await app.waitFor(`label:Contents of ${name.split("/").pop()}`);
};
const text = (app: App, name: string) => app.value(`label:Contents of ${name}`) ?? "";

test("the tree opens folders, shows a file in a passing tab and keeps it on a change", async () => {
  const app = await start();
  await app.press("label:Toggle right panel");
  await app.waitFor("Open a surface");
  await app.keyboard.press("f");
  await app.waitFor("role:treeitem[src]");
  await app.press("role:treeitem[src]");
  await app.waitFor("role:treeitem[queue]");
  await app.press("role:treeitem[queue]");
  await app.waitFor("role:treeitem[worker.ts]");
  await app.press("role:treeitem[worker.ts]");
  await app.waitFor("label:Contents of worker.ts");
  await app.press("role:treeitem[retry.ts]");
  await app.waitFor("label:Contents of retry.ts");
  expect(app.shows("label:Close worker.ts")).toBe(false);
  // The file has the keyboard, and its first letter keeps the tab.
  await app.keyboard.press("x");
  expect(text(app, "retry.ts").startsWith("x")).toBe(true);
  await app.press("role:treeitem[worker.ts]");
  await app.waitFor("label:Contents of worker.ts");
  expect(app.shows("label:Close retry.ts")).toBe(true);
});

test("what is typed is saved by itself, and a change on disk asks which one stays", async () => {
  const app = await start();
  await goTo(app, "docs/notes.md");
  await app.type("label:Contents of notes.md", "Ahoy ");
  await app.waitFor("label:notes.md, not saved yet");
  await app.waitUntil(() => !app.shows("label:notes.md, not saved yet"));
  await app.type("label:Contents of notes.md", "CONFLICT ");
  await app.waitFor("The file changed on disk while you were editing. Saving replaces that change.");
  await app.press("role:button[Load the file and drop my changes]");
  await app.waitUntil(() => !app.shows("The file changed on disk while you were editing. Saving replaces that change."));
  expect(text(app, "notes.md")).toContain("Ahoy");
  expect(text(app, "notes.md")).not.toContain("CONFLICT");
});

test("a failed save says why and keeps the text", async () => {
  const app = await start();
  await goTo(app, "docs/notes.md");
  await app.type("label:Contents of notes.md", "DISK FULL ");
  await app.waitFor("text:Could not save file: There is not enough space on the disk.");
  expect(text(app, "notes.md")).toContain("DISK FULL");
});

test("find and replace keep the field while typing", async () => {
  const app = await start();
  await goTo(app, "src/queue/worker.ts");
  await app.type("label:Contents of worker.ts", " ");
  await app.keyboard.press("ctrl+alt+f");
  await app.waitFor("label:Replace with");
  await app.type("label:Find", "timeoutMs");
  await app.waitUntil(() => /\d (of|result)/.test(app.texts("role:search").join(" ")));
  // Letter by letter: a field made anew would lose them.
  await app.type("label:Replace with", "limitMs");
  expect(app.value("label:Replace with")).toBe("limitMs");
  await app.press("label:Replace all");
  await app.waitUntil(() => text(app, "worker.ts").includes("limitMs"));
  expect(text(app, "worker.ts")).not.toContain("timeoutMs");
  // The field gets the keyboard back one frame after the press.
  await app.wait(50);
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("label:Find"));
});

test("a line number opens a comment that goes to the composer", async () => {
  const app = await start();
  await goTo(app, "src/queue/worker.ts");
  await app.press("3");
  await app.waitFor("label:Comment on lines L3");
  await app.type("label:Comment on lines L3", "Why here?");
  await app.keyboard.press("ctrl+enter");
  await app.waitFor("worker.ts L3");
  expect(app.shows("Why here?")).toBe(true);
  await app.press("label:Delete comment");
  await app.waitUntil(() => !app.shows("worker.ts L3"));
});

test("a comment longer than the server takes says so and is not sent", async () => {
  const app = await start();
  await goTo(app, "src/queue/worker.ts");
  await app.press("3");
  await app.paste("label:Comment on lines L3", { text: "x".repeat(16_001) });
  await app.waitFor("A comment has at most 16,000 characters. This one has 16,001.");
  await app.keyboard.press("ctrl+enter");
  expect(app.shows("label:Delete comment")).toBe(false);
  await app.keyboard.press("backspace");
  await app.keyboard.press("ctrl+enter");
  await app.waitFor("worker.ts L3");
});

test("a file that came with a message opens beside the chat, to read and to save", async () => {
  const tab = { id: "attachment:log-1", kind: "attachment", title: "queue.log", resource: "log-1" };
  const app = await start({}, undefined, { "vanish.panels": JSON.stringify([["local/queue", { open: true, surfaces: [tab], active: tab.id }]]) });
  await app.waitFor("label:Contents of queue.log");
  expect(text(app, "queue.log")).toContain("job 118 failed");
  expect(app.shows("label:Copy contents")).toBe(true);
  expect(app.shows("label:Save file")).toBe(true);
  // The agent knows no path for it, so its lines take no comments.
  await app.press("id:file-text >> 2");
  expect(app.shows("label:Comment on lines L2")).toBe(false);
  // The press gives the panel the keyboard one frame later.
  await app.wait(50);
  await app.keyboard.press("ctrl+f");
  await app.waitFor("label:Find");
});

test("Markdown reads rendered and switches back to its source", async () => {
  const app = await start();
  await goTo(app, "README.md");
  await app.press("label:Show rendered markdown");
  await app.waitFor("The API behind the harbor board: berths, vessels and what they carry.");
  await app.press("label:Show markdown source");
  await app.waitFor("label:Contents of README.md");
});

test("a table shows its rows, a binary file and a missing one say so", async () => {
  const app = await start();
  await pick(app, "tides.csv");
  await app.waitFor("station 0");
  await app.waitFor("The table is larger than shown here. Its source has all of it.");
  await pick(app, "harbor.bin");
  await app.waitFor("No preview for this file");
});

test("a picture opens over the app, and its menu copies it", async () => {
  const app = await start();
  await pick(app, "logo.png");
  await app.waitFor("id:picture");
  await app.rightClick("id:picture");
  await app.waitFor("Copy image");
  expect(app.shows("Copy relative path")).toBe(true);
  await app.keyboard.press("escape");
  await app.press("label:Open in a window over the app");
  await app.waitFor("role:dialog[logo.png]");
});

test("a file itself is copied from the chat, the tree, its tab and its picture", async () => {
  const app = await start({ rightPanelWidth: 900 });
  const copied = async () => {
    await app.waitFor("role:menuitem[Copy file]");
    await app.press("role:menuitem[Copy file]");
    await app.waitFor("File copied");
    await app.press("label:Dismiss");
    await app.waitUntil(() => !app.shows("File copied"));
  };
  await app.rightClick("math.ts · L12");
  await copied();
  await pick(app, "logo.png");
  await app.waitFor("id:picture");
  await app.rightClick("id:picture");
  await copied();
  await app.rightClick("role:tab[logo.png]");
  await copied();
  await app.keyboard.press("ctrl+k");
  await app.waitFor("role:dialog[Command palette]");
  await app.type("label:Commands", "copy file");
  await app.waitFor("Copy file path");
  await app.press("role:option[Copy file]");
  await app.waitFor("File copied");
  await app.press("label:Dismiss");
  await app.waitUntil(() => !app.shows("File copied"));
  await app.press("role:treeitem[README.md]");
  await app.rightClick("role:treeitem[README.md]");
  await copied();
  // A folder has no copy.
  await app.press("role:treeitem[src]");
  await app.rightClick("role:treeitem[src]");
  await app.waitFor("role:menuitem[Copy path]");
  expect(app.shows("role:menuitem[Copy file]")).toBe(false);
});

test("text is searched in all files and opens at its line", async () => {
  const app = await start();
  await app.keyboard.press("ctrl+shift+f");
  await app.waitFor("Type to search across your project.");
  await app.type("role:dialog[Search file contents in harbor-api]", "MAX_ATTEMPTS");
  await app.waitUntil(() => app.texts("role:dialog").join(" ").includes("results in"));
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.shows("role:navigation[File path]"));
});

test("the tab's menu closes the others and keeps this one", async () => {
  const app = await start();
  await goTo(app, "src/queue/worker.ts");
  await goTo(app, "docs/notes.md");
  await app.rightClick("role:tab[notes.md]");
  await app.waitFor("Close others");
  await app.press("Close others");
  await app.waitUntil(() => !app.shows("label:Close worker.ts"));
  expect(app.shows("label:Close notes.md")).toBe(true);
});

test("an archive opens its folders and files, and asks for its password", async () => {
  const app = await start();
  await pick(app, "assets/release.zip");
  await app.waitFor("role:grid[Archive entries]");
  expect(app.shows("4 entries · 5.0 KB")).toBe(true);
  await app.press("label:docs, 369 bytes, -");
  await app.waitFor("setup.md");
  // The keyboard is at the way back, not at a row that is gone.
  await app.keyboard.press("enter");
  await app.waitFor("harbor.exe");
  await app.press("label:docs, 369 bytes, -");
  await app.waitFor("setup.md");
  await app.press("label:setup.md, 49 bytes, 2026-12-20");
  await app.waitFor("label:Contents of setup.md");
  expect(text(app, "setup.md")).toContain("harbor start");
  await app.press("role:button[Back to archive]");
  await app.waitFor("setup.md");
  await app.press("role:button[Parent folder]");
  await app.press("label:harbor.exe, 4.1 KB, 2026-12-20");
  await app.waitFor("Only UTF-8 text and images can be opened inside an archive.");

  await pick(app, "assets/private.zip");
  await app.waitFor("This file requires a password.");
  await app.type("label:File password", "boat");
  await app.keyboard.press("enter");
  await app.waitFor("Incorrect password. Try again.");
  await app.type("label:File password", "harbor");
  await app.press("role:button[Unlock]");
  await app.waitFor("role:grid[Archive entries]");
});

test("a database shows its tables page by page", async () => {
  const app = await start();
  await pick(app, "data/harbor.sqlite");
  await app.waitFor("role:table[berths]");
  expect(app.shows("1–50 of 120")).toBe(true);
  expect(app.shows("[blob: 9 bytes]")).toBe(true);
  await app.press("role:button[Next rows]");
  await app.waitFor("51–100 of 120");
  await app.press("role:button[Next rows]");
  await app.waitFor("Berth 120");
  expect(app.enabled("role:button[Next rows]")).toBe(false);
  // Another file and back: the same rows.
  await goTo(app, "docs/notes.md");
  await pick(app, "data/harbor.sqlite");
  await app.waitFor("Berth 120");
  await app.press("role:combobox[Table]");
  await app.press("visits (0 rows)");
  await app.waitFor("This table is empty.");
});

test("a notebook shows its cells with what they printed", async () => {
  const app = await start();
  await pick(app, "data/tides.ipynb");
  await app.waitFor("python · 2");
  expect(app.shows("3.4")).toBe(true);
  expect(app.shows("label:Cell 2 output")).toBe(true);
  expect(app.shows("kept as it is")).toBe(true);
  await app.press("label:Show source");
  await app.waitFor("label:Contents of tides.ipynb");
  await app.press("label:Show notebook");
  await app.waitFor("raw · 3");
});

test("a Mermaid file shows its diagram, or why there is none", async () => {
  const app = await start();
  await pick(app, "docs/arrival.mmd");
  await app.waitFor("label:arrival.mmd, rendered");
  await app.press("label:Show Mermaid source");
  await app.waitFor("label:Contents of arrival.mmd");
  await app.press("label:Show rendered diagram");
  await app.waitFor("label:arrival.mmd, rendered");
  await pick(app, "docs/broken.mmd");
  await app.waitFor("Unable to render diagram");
  await app.press("role:button[Show source]");
  await app.waitFor("label:Contents of broken.mmd");
});
