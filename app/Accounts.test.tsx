// The pages for accounts, computers and Orca on the real server, with invented vendor programs,
// an invented Orca and an invented home folder: `scripts/accounts-test.sh` makes them and runs this
// file. A plain `nsh test` skips it, since it would act on the real ones. TERM says which it is:
// a test may read hardly any other variable.
import { expect, open, test } from "nsh/test";

/** Real programs answer, on a PC that may be busy. */
const slow = { timeout: 60_000 };
const only = (term: string) => (name: string, body: () => Promise<void>) => (process.env.TERM === term ? test : test.skip)(name, body, 300_000);
const live = only("vanish-invented");
const withoutOrca = only("vanish-programs-invented");

const start = (firstRunPending: boolean) =>
  open("./App.tsx", {
    platform: "windows",
    width: 1280,
    height: 1000,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, firstRunPending }) },
  });

async function settings(page: string, ready: string) {
  const app = await start(false);
  await app.waitFor("role:navigation[Sidebar]", slow);
  await app.openWithUrl(`vanish://settings/${page}`);
  await app.waitFor(ready, slow);
  return app;
}
const providers = () => settings("providers", "role:button[Add account]");

live("no computer of whoever runs this is found", async () => {
  const app = await settings("connections", "role:button[Get Tailscale]");
  expect(app.shows("Your other computers")).toBe(false);
});

live("the first steps show what is on this computer, and are gone once they were skipped", async () => {
  const app = await start(true);
  await app.waitFor("role:dialog[Set up your agents]", slow);
  await app.waitFor("Step 1 of 3", slow);
  // Codex is signed in, so the step is done.
  await app.waitFor("role:button[Continue]", slow);
  await app.press("role:button[Continue]");
  await app.waitFor("3 projects, 5 chats, 1 account and 1 server can be taken over.", slow);
  await app.press("role:button[Skip]");
  await app.waitFor("role:dialog[Add your first project]", slow);
  await app.press("role:button[Skip]");
  await app.waitUntil(() => (JSON.parse(app.storage()["vanish.settings"] ?? "{}") as { firstRunPending?: boolean }).firstRunPending === false, slow);
});

live("an account of Claude is added, signed in with a code, kept, signed out and removed", async () => {
  const app = await providers();
  const dialog = "role:dialog[Sign in to “Night shift”]";
  await app.press("role:button[Add account]");
  await app.type("role:dialog[Add account] >> label:Name", "Night shift");
  await app.press("role:dialog[Add account] >> role:button[Add account]");
  await app.waitFor(`${dialog} >> role:button[Sign in]`, slow);
  await app.press(`${dialog} >> role:button[Sign in]`);
  await app.waitFor(`${dialog} >> label:Code`, slow);
  await app.type(`${dialog} >> label:Code`, "the-code");
  await app.submit(`${dialog} >> label:Code`);
  await app.waitFor("Ready. It can be chosen in every new chat.", slow);
  await app.press("role:button[Done]");
  await app.waitFor("role:button[Night shift, Signed in]", slow);

  // Another start of the app reads it from the server.
  const later = await providers();
  await later.waitFor("role:button[Night shift, Signed in]", slow);
  await later.press("role:button[Night shift, Signed in]");
  await later.press("role:button[Sign out]");
  await later.press("role:alertdialog[Sign out of “Night shift”?] >> role:button[Sign out]");
  await later.waitFor("role:button[Night shift, Not signed in]", slow);
  await later.press("role:button[Remove Night shift]");
  await later.press("role:alertdialog >> role:button[Remove]");
  await later.waitUntil(() => !later.shows("role:button[Night shift, Not signed in]"), slow);
});

live("Antigravity names the page to open and is signed in with the code from it", async () => {
  const app = await providers();
  await app.waitFor("role:button[Antigravity, Sign-in not checked]", slow);
  await app.press("role:button[Antigravity, Sign-in not checked]");
  await app.press("role:region[Antigravity] >> role:button[Sign in]");
  await app.waitFor("role:button[Open browser]", slow);
  await app.press("role:button[Open browser]");
  await app.waitUntil(() => app.openedUrls().some((url) => url.startsWith("https://accounts.google.com/")), slow);
  await app.type("label:Code from the Antigravity page", "good-code");
  await app.press("role:button[Continue]");
  await app.waitFor("role:button[Antigravity, Signed in]", slow);
});

live("a secret variable is saved and never comes back", async () => {
  const app = await providers();
  await app.waitFor("role:button[Codex, Signed in]", slow);
  await app.press("role:button[Codex, Signed in]");
  await app.press("role:button[Add variable]");
  await app.type("role:region[Codex] >> label:Name >> nth=1", "EXTRA_API_KEY");
  await app.type("label:Value", "sk-invented");
  await app.press("role:button[Save]");
  await app.waitFor("Saved, not shown", slow);
  const later = await providers();
  await later.waitFor("role:button[Codex, Signed in]", slow);
  await later.press("role:button[Codex, Signed in]");
  await later.waitFor("EXTRA_API_KEY", slow);
  expect(later.shows("Saved, not shown")).toBe(true);
  expect(later.shows("sk-invented")).toBe(false);
});

live("Codex shows its plan, its models and how much is used", async () => {
  const app = await providers();
  await app.waitFor("role:button[Codex, Signed in]", slow);
  await app.press("role:button[Codex, Signed in]");
  await app.waitFor("GPT-6-SOL", slow);
  await app.waitFor("ChatGPT Pro 200 Subscription", slow);
  await app.waitFor("41% used", slow);
  await app.waitFor("22% used", slow);
  await app.press("role:switch[Show GPT-6-ASTRA in the model picker]");
  // Its row stays where it is until the page is opened again.
  await app.waitFor("4 models · 1 hidden", slow);
  await app.press("role:button[Use for new chats]");
  await app.waitFor("role:button[Let Vanish choose]", slow);
});

live("Orca is moved over, a chat that is open there as a copy, and a second time adds nothing", async () => {
  const app = await settings("orca", "role:button[Move over]");
  await app.waitFor("1 chat is open in Orca", slow);
  await app.waitFor("3 projects, 5 chats, 1 account and 1 server · 2 in Vanish already", slow);
  await app.press("role:checkbox[Take a copy]");
  await app.press("role:button[Move over]");
  await app.waitFor("3 projects, 6 chats, 1 account and 1 server added", slow);
  await app.press("role:button[Look again]");
  await app.waitFor("Nothing new · 13 in Vanish already", slow);

  // Another start of the app has all of it: the server is in the list and stays off.
  const later = await settings("connections", "role:button[Add server]");
  await later.waitFor("build", slow);
  await later.waitFor("Off · ada@build.harbor.example:2222", slow);
  await later.openWithUrl("vanish://settings/providers");
  await later.waitFor("role:button[ada@harbor.example, Not signed in]", slow);
});

live("a project that was moved over does without an account", async () => {
  const choose = async (app: Awaited<ReturnType<typeof providers>>, name: string) => {
    await app.waitFor("role:combobox[Project]", slow);
    await app.press("role:combobox[Project]");
    await app.press(`role:option[${name}]`);
  };
  const app = await providers();
  await choose(app, "lantern");
  await app.press("role:switch[Use Codex in this project]");
  await app.waitFor("Not in this project", slow);
  const later = await providers();
  await later.waitFor("role:button[Codex, Signed in]", slow);
  await later.press("role:button[Codex, Signed in]");
  await later.waitFor("Not used in lantern.", slow);
  await later.press("role:button[Use in all projects]");
  await later.waitUntil(() => !later.shows("Not used in lantern."), slow);
});

live("this computer has a name and an icon, which its server keeps", async () => {
  const more = "role:button[More for this computer]";
  const app = await settings("connections", more);
  await app.waitUntil(() => app.accessibility("role:switch[Run agents on this computer]")?.checked === "true", slow);
  await app.press(more);
  await app.waitUntil(() => app.accessibility("role:menuitem[Rename…]")?.disabled === false, slow);
  await app.press("role:menuitem[Rename…]");
  await app.clear("label:Name");
  await app.type("label:Name", "Workshop");
  await app.submit("label:Name");
  await app.waitFor("Workshop", slow);
  await app.waitFor("role:button[Copy the command for Claude Code]", slow);

  const later = await settings("connections", "Workshop");
  await later.press(more);
  await later.press("role:menuitem[Icon]");
  await later.press("role:menuitemcheckbox[Workstation]");
  const again = await settings("connections", "Workshop");
  await again.press(more);
  await again.press("role:menuitem[Icon]");
  await again.waitUntil(() => again.accessibility("role:menuitemcheckbox[Workstation]")?.checked === "true", slow);
});

withoutOrca("no computer of whoever runs this is found", async () => {
  await settings("connections", "role:button[Get Tailscale]");
});

withoutOrca("without Orca the chats of Claude Code and Codex are taken over, and a second time adds nothing", async () => {
  const app = await start(true);
  await app.waitFor("role:dialog[Set up your agents]", slow);
  await app.waitFor("Step 1 of 3", slow);
  await app.press("role:button[Continue]");
  await app.waitFor("role:dialog[Take over your chats]", slow);
  await app.press("role:button[Choose what to take]");
  await app.waitFor("1 chat is open in another program", slow);
  await app.press("role:checkbox[Take a copy]");
  await app.press("role:button[Move over]");
  await app.waitFor("3 projects and 6 chats added", slow);
  await app.press("role:button[Look again]");
  await app.waitFor("Nothing new · 9 in Vanish already", slow);
});
