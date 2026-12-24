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

test("the history and the logs say when they cannot be read, and try again", async () => {
  const app = await page("diagnostics", { settings: { diagnostics: { fails: "The log folder is locked." } } });
  await app.waitFor("Could not read the resource history");
  await app.waitFor("Could not read the logs");
  await app.waitFor("The log folder is locked.");
});

test("an export address is checked and saved, and a wrong one is not", async () => {
  const app = await page("diagnostics");
  await app.waitFor("label:Address for traces");
  await app.type("label:Address for traces", "localhost:4318");
  await app.waitFor("Enter an http:// or https:// address, or leave it empty to send nothing.");
  expect(app.enabled("role:button[Save]")).toBe(false);
  await app.clear("label:Address for traces");
  await app.type("label:Address for traces", "http://localhost:4318/v1/traces");
  await app.press("role:button[Test the address for traces]");
  await app.waitFor("Connected in 4 ms");
  await app.press("role:button[Save]");
  await app.waitFor("Saved. Restart the server to apply it.");
  await app.waitFor("Now: off. The saved address applies after a restart of the server.");
});
