// The accounts page on the real server, with invented vendor programs:
// `scripts/accounts-test.sh` starts both and runs this file. A plain `nsh test` skips it.
import { expect, open, test } from "nsh/test";

const live = process.env.VANISH_SERVER ? test : test.skip;

async function providers() {
  const app = await open("./App.tsx", {
    platform: "windows",
    width: 1280,
    height: 1000,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, firstRunPending: false }) },
  });
  await app.waitFor("role:navigation[Sidebar]");
  await app.openWithUrl("vanish://settings/providers");
  await app.waitFor("role:button[Add account]");
  return app;
}

live("an account of Claude is added, signed in with a code, kept, signed out and removed", async () => {
  const app = await providers();
  const dialog = "role:dialog[Sign in to “Night shift”]";
  await app.press("role:button[Add account]");
  await app.type("role:dialog[Add account] >> label:Name", "Night shift");
  await app.press("role:dialog[Add account] >> role:button[Add account]");
  await app.waitFor(`${dialog} >> role:button[Sign in]`);
  await app.press(`${dialog} >> role:button[Sign in]`);
  await app.waitFor(`${dialog} >> label:Code`);
  await app.type(`${dialog} >> label:Code`, "the-code");
  await app.submit(`${dialog} >> label:Code`);
  await app.waitFor("Ready. It can be chosen in every new chat.");
  await app.press("role:button[Done]");
  await app.waitFor("role:button[Night shift, Signed in]");

  // Another start of the app reads it from the server.
  const later = await providers();
  await later.press("role:button[Night shift, Signed in]");
  await later.press("role:button[Sign out]");
  await later.press("role:alertdialog[Sign out of “Night shift”?] >> role:button[Sign out]");
  await later.waitFor("role:button[Night shift, Not signed in]");
  await later.press("role:button[Remove Night shift]");
  await later.press("role:alertdialog >> role:button[Remove]");
  await later.waitUntil(() => !later.shows("role:button[Night shift, Not signed in]"));
});

live("a secret variable is saved and never comes back", async () => {
  const app = await providers();
  await app.press("role:button[Codex, Signed in]");
  await app.press("role:button[Add variable]");
  await app.type("role:region[Codex] >> label:Name >> nth=1", "EXTRA_API_KEY");
  await app.type("label:Value", "sk-invented");
  await app.press("role:button[Save]");
  await app.waitFor("Saved, not shown");
  const later = await providers();
  await later.press("role:button[Codex, Signed in]");
  await later.waitFor("EXTRA_API_KEY");
  expect(later.shows("Saved, not shown")).toBe(true);
  expect(later.shows("sk-invented")).toBe(false);
});

live("Codex shows its plan, its models and how much is used", async () => {
  const app = await providers();
  await app.press("role:button[Codex, Signed in]");
  await app.waitFor("GPT-6-SOL");
  await app.waitFor("ChatGPT Plus");
  await app.press("role:switch[Show GPT-6-ASTRA in the model picker]");
  await app.waitFor("Hidden from the picker");
  await app.press("role:button[Use for new chats]");
  await app.waitFor("role:button[Let Vanish choose]");
});
