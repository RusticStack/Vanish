import { expect, test } from "nsh/test";
import { page } from "./scenario";

test("archived threads are searched, brought back and deleted after a question", async () => {
  const app = await page("archive");
  await app.waitFor("Archived 5h ago · Created 1d ago");
  await app.type("label:Search archived threads", "nightly");
  await app.waitUntil(() => !app.shows("Draft the landing page"));
  await app.press("role:button[Unarchive Why does the nightly job run twice?]");
  await app.waitFor("No matching archived threads");
  await app.clear("label:Search archived threads");
  await app.press("role:button[Delete Draft the landing page]");
  await app.press("role:alertdialog >> role:button[Delete thread]");
  await app.waitUntil(() => !app.shows("Draft the landing page"));
  expect(app.shows("Split the upload worker from the API")).toBe(true);
});

test("a thread that cannot be brought back stays, and says why", async () => {
  const app = await page("archive", { settings: { archive: { fails: "The server is busy." } } });
  await app.press("role:button[Unarchive Draft the landing page]");
  await app.waitFor("Could not bring the thread back");
  expect(app.enabled("role:button[Unarchive Draft the landing page]")).toBe(true);
});

test("what one server does not tell is asked again, beside what the others told", async () => {
  const app = await page("archive", { settings: { archive: { problems: ["workstation did not answer."] } } });
  await app.waitFor("workstation did not answer.");
  await app.waitFor("Draft the landing page");
  await app.press("role:button[Try again]");
  await app.waitUntil(() => !app.shows("workstation did not answer."));
});

test("ten thousand archived threads open and scroll as few do", async () => {
  const app = await page("archive", { settings: { archive: { more: 10_000 } } });
  await app.waitFor("Prune tree 1");
  expect(app.texts().length).toBeLessThan(200);
});

test("a notice is found, read, and its source opened", async () => {
  const app = await page("about");
  await app.press("role:button[View licenses]");
  await app.type("label:Search licenses", "tok");
  await app.waitFor("1 of 4");
  await app.press("role:button[Notice of tokio 1.48.0]");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Permission is hereby granted")));
  await app.press("role:button[Open the source of tokio]");
  expect(app.openedUrls()).toEqual(["https://github.com/tokio-rs/tokio"]);
});

test("the first steps open again from About", async () => {
  const app = await page("about");
  await app.press("role:button[Open the first steps]");
  await app.waitFor("Set up your agents");
});
