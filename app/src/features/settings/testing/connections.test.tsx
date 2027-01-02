import { expect, test } from "nsh/test";
import { page } from "./scenario";

test("choosing a replacement local server takes effect on restart", async () => {
  const app = await page("connections", { connections: "replacement" });
  await app.press("role:button[Use replacement…]");
  await app.waitFor("role:alertdialog[Use the replacement server?]");
  await app.press("role:button[Cancel]");
  await app.press("role:button[Use replacement…]");
  await app.press("role:button[Use after restart]");
  await app.waitFor("Quit and reopen Vanish to use the selected server.");
  expect(app.shows("role:button[Use replacement…]")).toBe(false);
});

test("forgetting a repointed computer is separate from uninstalling Vanish", async () => {
  const app = await page("connections", { connections: "replacement" });
  await app.press("role:button[More for Harbor laptop]");
  await app.press("role:menuitem[Forget connection…]");
  await app.waitFor("role:dialog[Remove “Harbor laptop”?]");
  expect(app.shows("Also stop Vanish there and remove its program")).toBe(false);
  await app.press("role:button[Cancel]");
  await app.waitFor("role:switch[Connect to Harbor laptop]");
});

test("a server from the ssh config is looked at, then added; the password goes to ssh", async () => {
  const app = await page("connections");
  await app.press("role:button[Add server]");
  await app.press("role:button[orchard-prod, deploy@10.0.4.17]");
  expect(app.value("label:User name")).toBe("deploy");
  await app.press("role:button[Continue]");
  await app.waitFor("role:dialog[Sign in to deploy@10.0.4.17]");
  await app.type("label:deploy@10.0.4.17's password:", "wrong");
  await app.submit("label:deploy@10.0.4.17's password:");
  await app.waitFor("The last answer was not accepted. Try again.");
  expect(app.value("label:deploy@10.0.4.17's password:")).toBe("");
  await app.type("label:deploy@10.0.4.17's password:", "right");
  await app.submit("label:deploy@10.0.4.17's password:");
  await app.waitFor("role:dialog[Connect to deploy@10.0.4.17]");
  await app.waitFor("Ubuntu 24.04, x64");
  await app.press("role:button[Connect]");
  await app.waitFor("role:switch[Connect to orchard-prod]");
  await app.waitFor("Connected · deploy@10.0.4.17");
});

test("the shortcuts of the first nine choose a server while the list is there", async () => {
  const app = await page("connections");
  await app.press("role:button[Add server]");
  await app.waitFor("role:button[orchard-prod, deploy@10.0.4.17]");
  await app.keyboard.press("mod+1");
  expect(app.value("label:Server")).toBe("orchard-prod");
  expect(app.value("label:User name")).toBe("deploy");
  await app.clear("label:Server");
  await app.type("label:Server", "10.9.9.9");
  await app.waitFor("No server in your ssh config matches “10.9.9.9”. An address still works.");
});

test("a server where Vanish is installed but stopped says so before it is added", async () => {
  const app = await page("connections");
  await app.press("role:button[Add server]");
  await app.press("role:button[orchard-staging, deploy@10.0.4.18]");
  await app.press("role:button[Continue]");
  await app.waitFor("Version 0.0.9 is installed, but not running. Vanish installs version 0.1.0 and starts it.");
});

test("an unknown host key is never accepted by the app", async () => {
  const app = await page("connections");
  await app.press("role:button[Add server]");
  await app.type("label:Server", "stranger");
  await app.submit("label:Server");
  await app.waitFor("This server's key is not known yet. Connect once with ssh in a terminal, check the key and accept it, then try again.");
  expect(app.shows("role:dialog[Add server]")).toBe(true);
});

test("a server that does not answer says what was tried and what to do", async () => {
  const app = await page("connections");
  await app.waitFor("gpu-box does not answer.");
  await app.press("role:button[Details for gpu-box]");
  await app.waitFor("gpu.lantern.example answers on port 22");
  await app.waitFor("What to try");
  await app.press("role:button[Try now]");
  await app.waitFor("Connected · ada@gpu.lantern.example");
  expect(app.shows("gpu-box does not answer.")).toBe(false);
});

test("an older server is updated", async () => {
  const app = await page("connections");
  await app.waitFor("Connected · ada@build.harbor.example:2222 · v0.0.9");
  await app.press("role:button[Update Vanish on build]");
  await app.waitFor("Connected · ada@build.harbor.example:2222");
  await app.waitUntil(() => !app.shows("role:button[Update Vanish on build]"));
});

test("a computer is shown as what its owner chose", async () => {
  const app = await page("connections");
  await app.press("role:button[More for build]");
  await app.press("role:menuitem[Icon]");
  await app.waitFor("detected");
  await app.press("role:menuitemcheckbox[Workstation]");
  const closed = () => app.waitUntil(() => !app.shows("role:menuitem[Icon]"));
  await closed();
  await app.press("role:button[More for build]");
  await app.press("role:menuitem[Icon]");
  const ticked = (name: string) => app.accessibility("role:menuitemcheckbox[" + name + "]")?.checked;
  expect([ticked("Workstation"), ticked("Cloud VM")]).toEqual(["true", "false"]);
  await app.press("role:menuitemcheckbox[Cloud VM]");
  await closed();
  await app.press("role:button[More for gpu-box]");
  await app.press("role:menuitem[Icon]");
  await app.waitFor("Connect to this computer to change its icon.");
});

test("this computer gets a name, and its own back", async () => {
  const app = await page("connections");
  await app.press("role:button[More for this computer]");
  await app.press("role:menuitem[Rename…]");
  await app.clear("label:Name");
  await app.type("label:Name", "Workshop");
  await app.submit("label:Name");
  await app.waitFor("Workshop");
  await app.waitUntil(() => !app.shows("role:menuitem[Rename…]"));
  await app.press("role:button[More for this computer]");
  await app.press("role:menuitem[Rename…]");
  await app.clear("label:Name");
  await app.press("role:button[Rename]");
  await app.waitFor("DESK");
});

test("an agent of one's own gets the address and a ready command", async () => {
  const app = await page("connections");
  await app.press("role:button[Copy the address for agents]");
  await app.waitUntil(() => app.clipboard() === "http://127.0.0.1:4711/mcp");
  await app.press("role:button[Copy the command for Claude Code]");
  await app.waitUntil(() => app.clipboard() === 'claude mcp add --transport http vanish http://127.0.0.1:4711/mcp --header "x-vanish-app: 1"');
});

test("removing a server asks first and says what stays", async () => {
  const app = await page("connections");
  await app.press("role:button[More for build]");
  await app.press("Remove…");
  await app.waitFor("role:dialog[Remove “build”?]");
  await app.press("role:button[Remove]");
  await app.waitUntil(() => !app.shows("role:switch[Connect to build]"));
});

test("a WSL distribution is off until it is switched on, and switching it off asks first", async () => {
  const app = await page("connections");
  await app.waitFor("Linux on this computer");
  const on = () => app.accessibility("role:switch[Connect to Ubuntu]")?.checked;
  expect(on()).toBe("false");
  await app.press("role:switch[Connect to Ubuntu]");
  await app.waitFor("Starting Vanish there…");
  await app.waitUntil(() => !app.shows("Starting Vanish there…"));
  await app.press("role:switch[Connect to Ubuntu]");
  await app.waitFor("Stop running agents in Ubuntu?");
  await app.press("role:button[Turn off]");
  await app.waitUntil(() => on() === "false");
});

test("Vanish is removed from a WSL distribution, which stays in the list", async () => {
  const app = await page("connections");
  await app.press("role:switch[Connect to Ubuntu]");
  // The menu is built again when the connection is there, and a press at that moment is lost.
  await app.waitFor("Starting Vanish there…");
  await app.waitUntil(() => !app.shows("Starting Vanish there…"));
  await app.press("role:button[More for Ubuntu]");
  await app.press("role:menuitem[Remove Vanish from it…]");
  await app.waitFor("Remove Vanish from Ubuntu?");
  await app.press("role:button[Remove]");
  await app.waitUntil(() => app.accessibility("role:switch[Connect to Ubuntu]")?.checked === "false");
});

test("without Tailscale the page says how to get it", async () => {
  const app = await page("connections", { connections: "no-tailscale" });
  await app.waitFor("role:button[Get Tailscale]");
  expect(app.shows("Your other computers")).toBe(false);
});

test("a list that could not be read is tried again", async () => {
  const app = await page("connections", { connections: "failed" });
  await app.waitFor("Computers could not be loaded");
  await app.waitFor("Could not look for computers");
  await app.press("role:button[Try again]");
  await app.waitFor("Your other computers");
});
