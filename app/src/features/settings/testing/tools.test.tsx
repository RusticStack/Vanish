import { expect, test } from "nsh/test";
import { page } from "./scenario";

test("an MCP server is added, says what is missing, and signs in by itself", async () => {
  const app = await page("tools");
  await app.press("role:button[Add server]");
  await app.press("role:tab[URL]");
  await app.press("role:dialog[Add an MCP server] >> role:button[Add server]");
  await app.waitFor("Use lowercase letters, digits, - and _, starting with a letter.");
  await app.type("label:Name", "notes");
  await app.type("label:URL", "https://notes.example.test/mcp");
  await app.press("role:dialog[Add an MCP server] >> role:button[Add server]");
  await app.waitFor("role:dialog[Sign in to notes]");
  await app.press("role:button[Open sign-in page]");
  expect(app.openedUrls()).toEqual(["https://example.test/authorize"]);
  await app.type("label:Address of the page your browser opened", "http://localhost/callback");
  await app.press("role:button[Finish sign-in]");
  await app.waitFor("That address holds no answer of the sign-in page. Copy the whole address.");
  await app.clear("label:Address of the page your browser opened");
  await app.type("label:Address of the page your browser opened", "http://localhost/callback?code=1");
  await app.press("role:button[Finish sign-in]");
  await app.waitFor("role:button[Sign out of notes]");
});

test("a server of an agent is taken over once, and says what it leaves out", async () => {
  const app = await page("tools");
  await app.press("role:button[Add figma to Vanish]");
  await app.waitFor("Vanish does not take over these settings: timeout.");
  await app.press("role:dialog[Add figma to Vanish] >> role:button[Add server]");
  await app.waitUntil(() => !app.shows("role:button[Add figma to Vanish]"));
  await app.waitFor("role:button[Edit figma]");
});

test("a server is removed after a question, and turned on again", async () => {
  const app = await page("tools");
  await app.press("role:button[Turn postgres back on for agents in Vanish]");
  await app.waitUntil(() => !app.shows("role:button[Turn postgres back on for agents in Vanish]"));
  await app.press("role:button[Remove linear from Vanish]");
  await app.waitFor("Vanish signs out, unless another configuration uses this sign-in.");
  await app.press("role:alertdialog[Remove linear?] >> role:button[Remove]");
  await app.waitUntil(() => !app.shows("role:button[Edit linear]"));
});

test("a refused save keeps the form with what was typed", async () => {
  const app = await page("tools", { settings: { mcp: { fails: "The settings file is read-only." } } });
  await app.press("role:button[Edit playwright]");
  await app.type("label:Command", "bunx");
  await app.press("role:button[Save]");
  await app.waitFor("The settings file is read-only.");
  expect(app.value("label:Command")).toContain("bunx");
});

test("a project sees that the servers are for all projects, and its own ones", async () => {
  const app = await page("tools", { settings: { mcp: { state: { own: [{ name: "warehouse", address: "npx warehouse-mcp", command: true, group: "other", canSignIn: false, unreachable: false, off: false }] } } } });
  await app.press("role:combobox[Project]");
  await app.press("role:option[harbor-api]");
  await app.waitFor("Only agents that work in this project get these.");
  await app.waitFor("These servers are for all projects. Choose All projects to change them.");
  expect(app.enabled("role:button[Add server]")).toBe(false);
  await app.press("role:button[Remove warehouse from Vanish]");
  await app.press("role:alertdialog[Remove warehouse?] >> role:button[Remove]");
  await app.waitUntil(() => !app.shows("Only agents that work in this project get these."));
});
