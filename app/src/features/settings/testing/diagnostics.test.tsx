import { expect, test } from "nsh/test";
import { page } from "./scenario";

test("a process folds its own, stops, and is killed only after a question", async () => {
  const app = await page("diagnostics");
  await app.waitFor("node.exe");
  await app.press("role:button[Processes of claude.exe]");
  await app.waitUntil(() => !app.shows("role:group[node.exe, Below an agent]"));
  await app.press("role:button[Stop codex.exe 6044]");
  await app.waitUntil(() => !app.shows("role:group[codex.exe, Agent]"));
  await app.press("role:button[Kill cargo.exe 7760]");
  await app.press("role:alertdialog[Kill cargo.exe?] >> role:button[Kill]");
  await app.waitUntil(() => !app.shows("role:group[cargo.exe, Below a terminal]"));
  expect(app.shows("role:button[Stop vanish-server.exe 4120]")).toBe(false);
});

test("with several servers the page is about one of them, whatever the project", async () => {
  const servers = ["local", "studio"].map((server) => ({ server, settings: {}, away: false }));
  const app = await page("diagnostics", { settings: { servers } });
  await app.waitFor("role:combobox[Server]");
  expect(app.shows("role:combobox[Project]")).toBe(false);
});

test("the history says when it cannot be read, and the folder of the logs when it cannot be opened", async () => {
  const app = await page("diagnostics", { settings: { diagnostics: { fails: "The log folder is locked." } } });
  await app.waitFor("Could not read the resource history");
  await app.press("role:button[Open the logs folder of the server]");
  await app.waitFor("Could not open the folder");
});
