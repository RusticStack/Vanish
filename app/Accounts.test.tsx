// The pages for accounts, computers and Orca on the real server, with an invented Orca and an
// invented home folder: `scripts/accounts-test.sh` makes them and runs this
// file. A plain `nsh test` skips it, since it would act on the real ones.
import { expect, open, test } from "nsh/test";

const live = process.env.VANISH_INVENTED_HOME ? test : test.skip;

async function settings(page: string, ready: string) {
  const app = await open("./App.tsx", {
    platform: "windows",
    width: 1280,
    height: 1000,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, firstRunPending: false }) },
  });
  await app.waitFor("role:navigation[Sidebar]");
  await app.openWithUrl(`vanish://settings/${page}`);
  await app.waitFor(ready);
  return app;
}
const providers = () => settings("providers", "role:button[Add account]");

// The server of a development build runs no vendor's program, so nobody signs in here.
live("an account is added under its own name, is there after another start, and is removed", async () => {
  const app = await providers();
  await app.press("role:button[Add account]");
  await app.type("role:dialog[Add account] >> label:Name", "Night shift");
  await app.press("role:dialog[Add account] >> role:button[Add account]");
  await app.waitFor("role:dialog[Sign in to “Night shift”]");
  await app.press("role:button[Later]");
  await app.waitFor("role:button[Night shift, Off]");

  const later = await providers();
  await later.press("role:button[Night shift, Off]");
  await later.waitFor("This server only runs the replay agent.");
  await later.press("role:button[Remove Night shift]");
  await later.press("role:alertdialog >> role:button[Remove]");
  await later.waitUntil(() => !later.shows("role:button[Night shift, Off]"));
});

live("a secret variable is saved and never comes back", async () => {
  const app = await providers();
  await app.press("role:button[Codex, Off]");
  await app.press("role:button[Add variable]");
  await app.type("role:region[Codex] >> label:Name >> nth=1", "EXTRA_API_KEY");
  await app.type("label:Value", "sk-invented");
  await app.press("role:button[Save]");
  await app.waitFor("Saved, not shown");
  const later = await providers();
  await later.press("role:button[Codex, Off]");
  await later.waitFor("EXTRA_API_KEY");
  expect(later.shows("Saved, not shown")).toBe(true);
  expect(later.shows("sk-invented")).toBe(false);
});

live("Orca is moved over, a chat that is open there as a copy, and a second time adds nothing", async () => {
  const app = await settings("orca", "role:button[Move over]");
  await app.waitFor("1 chat is open in Orca");
  await app.waitFor("3 projects, 5 chats, 1 account and 1 server · 2 in Vanish already");
  await app.press("role:checkbox[Take a copy]");
  await app.press("role:button[Move over]");
  await app.waitFor("3 projects, 6 chats, 1 account and 1 server added");
  await app.press("role:button[Look again]");
  await app.waitFor("Nothing new · 13 in Vanish already");

  // Another start of the app has all of it: the server is in the list and stays off.
  const later = await settings("connections", "This PC");
  await later.waitFor("build");
  await later.waitFor("ada@build.harbor.example:2222");
  await later.openWithUrl("vanish://settings/providers");
  await later.waitFor("role:button[ada@harbor.example, Off]");
});
