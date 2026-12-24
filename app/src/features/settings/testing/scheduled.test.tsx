import { expect, test } from "nsh/test";
import { page } from "./scenario";

test("without a task the examples start one", async () => {
  const app = await page("scheduled", { settings: { tasks: { tasks: [] } } });
  await app.waitFor("No scheduled tasks yet");
  await app.press("role:button[Use the template Triage new issues]");
  await app.waitFor("role:dialog[New scheduled task]");
  expect(app.value("label:Title")).toBe("Triage new issues");
  await app.press("role:button[Create task]");
  await app.waitFor("role:switch[Run Triage new issues]");
});

test("a task says what is missing, and is saved", async () => {
  const app = await page("scheduled");
  await app.press("role:button[New task]");
  await app.press("role:button[Create task]");
  await app.waitFor("Give the task a title.");
  await app.type("label:Title", "Tidy up");
  await app.waitFor("Write what the agent should do.");
  await app.type("label:Prompt", "Remove dead code.");
  await app.press("role:tab[Every interval]");
  await app.press("role:button[Increase Interval]");
  await app.press("role:button[Create task]");
  await app.waitFor("role:switch[Run Tidy up]");
  expect(app.texts().some((text) => text.startsWith("Every 16 min · Next run in"))).toBe(true);
});

test("a task runs now, pauses, and is deleted after a question", async () => {
  const app = await page("scheduled");
  await app.press("role:button[Actions for Nightly dependency check]");
  await app.press("role:menuitem[Run now]");
  await app.waitFor("Running");
  await app.press("role:switch[Run Nightly dependency check]");
  await app.waitFor("Daily at 02:00 · Paused");
  await app.press("role:button[Actions for Nightly dependency check]");
  await app.press("role:menuitem[Delete]");
  await app.press("role:alertdialog[Delete Nightly dependency check?] >> role:button[Delete]");
  await app.waitUntil(() => !app.shows("role:switch[Run Nightly dependency check]"));
});

test("the requests of a webhook show what became of them", async () => {
  const app = await page("scheduled");
  await app.press("role:button[Actions for Deploy failed]");
  await app.press("role:menuitem[Requests]");
  await app.waitFor("body.action does not equal failed");
  await app.press("role:button[Ran, POST, 1h ago]");
  await app.waitFor("Signature verified");
  await app.press("role:dialog[Requests to Deploy failed] >> role:button[Back]");
  await app.waitFor("body.action does not equal failed");
});

test("a refused save keeps the form", async () => {
  const app = await page("scheduled", { settings: { tasks: { fails: "The database is locked." } } });
  await app.press("role:button[Actions for Nightly dependency check]");
  await app.press("role:menuitem[Edit]");
  await app.press("role:button[Save task]");
  await app.waitFor("The database is locked.");
  expect(app.value("label:Title")).toBe("Nightly dependency check");
});
