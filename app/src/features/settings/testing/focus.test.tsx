import { expect, test } from "nsh/test";
import { page } from "./scenario";

// The keys go to whatever has the focus, so a field that is built anew while it is typed in gets only the first one.
type App = Awaited<ReturnType<typeof page>>;
async function keys(app: App, field: string, text: string) {
  await app.type(field, text[0]!);
  for (const key of text.slice(1)) await app.keyboard.press(key);
  await app.wait(20);
  expect(app.value(field)).toBe(text);
}

test("the fields of an MCP server keep the focus while they are typed in", async () => {
  const app = await page("tools");
  await app.press("role:button[Add server]");
  await keys(app, "label:Name", "files");
  await keys(app, "label:Command", "npx");
  await app.press("role:button[Add variable]");
  await keys(app, "label:Variable name", "key");
  await app.press("role:tab[URL]");
  await keys(app, "label:URL", "abc");
});

test("the fields of a scheduled task keep the focus while they are typed in", async () => {
  const app = await page("scheduled");
  await app.press("role:button[New task]");
  await keys(app, "label:Title", "tidy");
  await keys(app, "label:Base branch", "dev");
  await app.press("role:tab[On webhook]");
  await app.press("role:button[Add filter]");
  await keys(app, "label:Filter 1: path", "body");
  await keys(app, "label:Key of a repeated request", "abc");
});
