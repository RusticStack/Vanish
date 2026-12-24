import { expect, test } from "nsh/test";
import { page } from "./scenario";

test("a 1Password account is added, and says what is missing first", async () => {
  const app = await page("secrets", { settings: { secretStores: [] } });
  await app.waitFor("No password manager");
  await app.press("role:button[Add provider]");
  await app.press("role:button[Add account]");
  await app.waitFor("Enter the 1Password account.");
  await app.type("label:Name", "Work");
  await app.type("label:Account", "work.1password.com");
  await app.press("role:button[Add account]");
  await app.waitFor("1Password · work.1password.com");
  expect(app.shows("role:dialog[Add a 1Password account]")).toBe(false);
});

test("an account that is a mail address is hidden until asked, and removing names what reads from it", async () => {
  const app = await page("secrets");
  await app.waitFor("role:button[Show the account]");
  expect(app.texts().some((text) => text.includes("robin@example.test"))).toBe(false);
  await app.press("role:button[Show the account]");
  await app.waitFor("1Password · robin@example.test");
  await app.press("role:button[Remove Personal]");
  await app.waitFor("These read from it and lose their value: Claude · ANTHROPIC_BASE_URL. The secrets themselves stay where they are.");
  await app.press("role:alertdialog[Remove Personal?] >> role:button[Remove]");
  await app.waitFor("No password manager");
});
