import { expect, test } from "nsh/test";
import { page } from "./scenario";

test("an account is added with its own name and signs in with the code of the vendor's page", async () => {
  const app = await page("providers");
  const code = "role:dialog[Sign in to “Night shift”] >> label:Code";
  await app.press("role:button[Add account]");
  await app.waitFor("role:dialog[Add account]");
  await app.type("role:dialog[Add account] >> label:Name", "Night shift");
  await app.press("role:dialog[Add account] >> role:button[Add account]");
  await app.waitFor("role:dialog[Sign in to “Night shift”]");
  await app.press("role:dialog[Sign in to “Night shift”] >> role:button[Sign in]");
  await app.waitFor(code);
  await app.press("role:dialog[Sign in to “Night shift”] >> role:button[Open browser]");
  await app.waitUntil(() => app.openedUrls().some((url) => url.startsWith("https://claude.ai/")));
  await app.type(code, "wrong");
  await app.submit(code);
  await app.waitFor("The code was not accepted. Start the sign-in again to get a new one.");
  await app.press("role:dialog[Sign in to “Night shift”] >> role:button[Try again]");
  await app.waitFor(code);
  await app.type(code, "abc#123");
  await app.submit(code);
  await app.waitFor("Ready. It can be chosen in every new chat.");
  await app.press("role:button[Done]");
  await app.waitFor("role:button[Night shift, Signed in]");
});

test("an account of Antigravity goes on to the vendor's page by itself, can be cancelled, and signs in with the page's code", async () => {
  const app = await page("providers");
  const dialog = "role:dialog[Sign in to “Antigravity 2”]";
  await app.press("role:button[Add account]");
  await app.press("role:dialog[Add account] >> role:radio[Antigravity]");
  await app.press("role:dialog[Add account] >> role:button[Add account]");
  await app.waitFor(`${dialog} >> role:button[Open browser]`);
  await app.press(`${dialog} >> role:button[Cancel sign-in]`);
  await app.waitUntil(() => !app.shows("role:button[Open browser]"));
  await app.press(`${dialog} >> role:button[Sign in]`);
  await app.waitFor(`${dialog} >> role:button[Open browser]`);
  await app.press(`${dialog} >> role:button[Open browser]`);
  await app.waitUntil(() => app.openedUrls().some((url) => url.startsWith("https://accounts.google.com/")));
  await app.type(`${dialog} >> label:Code from the Antigravity page`, "4/0AbC");
  await app.press(`${dialog} >> role:button[Continue]`);
  await app.waitFor("Ready. It can be chosen in every new chat.");
});

test("a project does without an account, and uses it again", async () => {
  const app = await page("providers");
  await app.press("role:combobox[Project]");
  await app.press("role:option[harbor-api]");
  await app.press("role:switch[Use Claude Work in this project]");
  await app.waitFor("Not in this project");
  await app.press("role:combobox[Project]");
  await app.press("role:option[All projects]");
  expect(app.accessibility("role:switch[Use Claude Work]")?.checked).toBe("true");
  await app.press("role:button[Claude Work, Signed in]");
  await app.waitFor("Not used in harbor-api.");
  await app.press("role:button[Use in all projects]");
  await app.waitUntil(() => !app.shows("Not used in harbor-api."));
});

test("all programs that have a newer version are updated at once", async () => {
  const app = await page("providers");
  await app.press("role:button[Update all]");
  await app.waitUntil(() => !app.shows("Update available") && !app.shows("role:button[Update all]"));
  expect(app.shows("role:button[Codex, Signed in]")).toBe(true);
});

test("a name that is taken and a refused save keep what was typed", async () => {
  const app = await page("providers");
  const name = "role:dialog[Add account] >> label:Name";
  await app.press("role:button[Add account]");
  await app.waitFor(name);
  await app.type(name, "Studio");
  await app.submit(name);
  await app.waitFor("Another account has this name.");
  await app.clear(name);
  await app.type(name, "Refused");
  await app.submit(name);
  await app.waitFor("Could not add the account");
  expect(app.value(name)).toBe("Refused");
});

test("signing out asks first and leaves the account in the list", async () => {
  const app = await page("providers");
  await app.press("role:button[Claude Work, Signed in]");
  await app.waitFor("role:region[Claude Work]");
  await app.press("role:button[Sign out]");
  await app.waitFor("role:alertdialog[Sign out of “Claude Work”?]");
  await app.press("role:button[Cancel]");
  await app.waitUntil(() => app.shows("role:button[Claude Work, Signed in]"));
  await app.press("role:button[Sign out]");
  await app.press("role:alertdialog[Sign out of “Claude Work”?] >> role:button[Sign out]");
  await app.waitFor("role:button[Claude Work, Not signed in]");
});

test("one account starts all new chats, also in place of another provider's, and the choice can be taken back", async () => {
  const app = await page("providers");
  await app.press("role:button[Codex, Signed in]");
  await app.waitFor("They start with “Claude” now.");
  await app.press("role:button[Use for new chats]");
  await app.waitFor("They start with this account and GPT-6.1 Codex, unless a project has its own choice.");
  await app.press("role:button[Claude, Signed in]");
  await app.waitFor("They start with “Codex” now.");
  await app.press("role:button[Codex, Signed in]");
  await app.press("role:button[Let Vanish choose]");
  await app.waitFor("Vanish chooses the account now.");
});

test("an account that is signed out or off cannot start new chats, and the page says why", async () => {
  const app = await page("providers");
  await app.press("role:button[Studio, Not signed in]");
  await app.waitFor("Sign in first to start new chats with this account.");
  await app.press("role:button[Claude, Signed in]");
  await app.press("role:switch[Use Claude]");
  await app.waitFor("They should start with this account, but it is off. Turn it on, or let Vanish choose.");
});

test("limits say how much is used and when they start over", async () => {
  const app = await page("providers", {}, { clock: { time: new Date(2026, 11, 23, 14, 0) } });
  await app.press("role:button[Claude, Signed in]");
  await app.waitFor("63% used");
  await app.waitFor("Resets in 2h 14m, today 16:14");
  await app.waitFor("92% used");
});

test("an address stays hidden until it is asked for", async () => {
  const app = await page("providers");
  await app.press("role:button[Claude Work, Signed in]");
  await app.waitFor("l•••@lantern.example");
  expect(app.shows("lovelace@lantern.example")).toBe(false);
  await app.press("role:button[Show the e-mail address]");
  await app.waitFor("lovelace@lantern.example");
});

test("models are hidden, and one of the owner's own is added once", async () => {
  const app = await page("providers");
  await app.press("role:button[Claude, Signed in]");
  await app.press("role:switch[Show Claude Sonnet 5 in the model picker]");
  await app.waitFor("5 models · 1 favorite · 2 hidden");
  await app.press("role:button[Add model]");
  await app.type("label:Model id", "claude-haiku-5");
  await app.submit("label:Model id");
  await app.waitFor("This model comes with the provider already.");
  await app.clear("label:Model id");
  await app.type("label:Model id", "claude-next");
  await app.submit("label:Model id");
  await app.waitFor("6 models · 1 favorite · 2 hidden");
  await app.waitFor("Added by you");
});

test("a saved secret is never shown, and a name that looks like one is kept secret", async () => {
  const app = await page("providers");
  await app.press("role:button[Claude, Signed in]");
  await app.waitFor("Saved, not shown");
  await app.press("role:button[Add variable]");
  await app.type("label:Value", "sk-invented");
  await app.type("role:region[Claude] >> label:Name >> nth=1", "EXTRA_API_KEY");
  await app.press("role:button[Save]");
  await app.waitFor("EXTRA_API_KEY");
  expect(app.count("Saved, not shown")).toBe(2);
  expect(app.shows("sk-invented")).toBe(false);
});

test("a program that is missing is downloaded, and the page says how far it is", async () => {
  const app = await page("providers", { accounts: "fresh" });
  await app.press("role:button[Claude, Not installed]");
  await app.press("role:button[Install Claude Code]");
  await app.waitFor("role:button[Cancel installation]");
  await app.waitFor("Installed, v2.4.19.");
  await app.waitFor("role:button[Claude, Not signed in]");
});

test("CLI accounts leave sign-in to the vendor and refresh their model list", async () => {
  const app = await page("providers");
  await app.press("role:button[Devin, Not signed in]");
  await app.waitFor("role:button[Refresh Devin models]");
  await app.press("role:button[Refresh Devin models]");
  await app.waitUntil(() => !app.shows("Checking…"));
  expect(app.shows("role:button[Sign in]")).toBe(false);
  await app.press("role:button[Grok Build, Available]");
  await app.waitFor("role:button[Refresh Grok Build models]");
  await app.press("role:button[Refresh Grok Build models]");
  await app.waitUntil(() => !app.shows("Checking…"));
  expect(app.shows("role:button[Sign in]")).toBe(false);
  expect(app.shows("label:Usage access")).toBe(false);
  expect(app.shows("role:button[Add model]")).toBe(false);
  await app.press("role:button[Claude, Signed in]");
  await app.waitFor("role:button[Change account]");
});

test("a list that could not be loaded is tried again", async () => {
  const app = await page("providers", { accounts: "failed" });
  await app.waitFor("Accounts could not be loaded");
  await app.press("role:button[Try again]");
  await app.waitFor("role:button[Claude Work, Signed in]");
});
