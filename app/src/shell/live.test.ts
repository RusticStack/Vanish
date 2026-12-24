import { expect, open, test, type App } from "nsh/test";

const reads = async (app: App) => {
  await app.press("role:button[Count]");
  const text = app.texts().find((line) => line.endsWith(" reads"));
  return Number(text?.split(" ")[0]);
};

test("only the rows on screen are read, and then only the one that changed", async () => {
  const app = await open("../fixtures/live-list.tsx", { platform: "windows", width: 900, height: 500 });
  const before = await reads(app);
  expect(before).toBeGreaterThan(5);
  expect(before).toBeLessThan(120);
  await app.press("role:button[Rename]");
  await app.waitFor("Renamed");
  expect(await reads(app)).toBe(before + 1);
});

test("a row that left before it was ever drawn shows nothing until its key goes too", async () => {
  const app = await open("../fixtures/live-list.tsx", { platform: "windows", width: 900, height: 500 });
  await app.press("role:button[Lose the last]");
  await app.wheel("Row 5", { y: 100_000 });
  await app.waitFor("Row 1998");
  expect(app.shows("Row 1999")).toBe(false);
  await app.press("role:button[Tell it]");
  expect(app.shows("Row 1998")).toBe(true);
});

test("rows that come, move and go are drawn where they belong", async () => {
  const app = await open("../fixtures/live-list.tsx", { platform: "windows", width: 900, height: 500 });
  await app.press("role:button[Insert]");
  await app.waitFor("New row");
  await app.press("role:button[Move row 5 up]");
  await app.waitUntil(() => app.layout("Row 5")!.y < app.layout("New row")!.y);
  await app.press("role:button[Keep two]");
  await app.waitUntil(() => !app.shows("New row"));
  expect(app.shows("Row 1")).toBe(true);
  await app.press("role:button[Clear]");
  await app.waitUntil(() => !app.shows("Row 0"));
  await app.press("role:button[Bring back]");
  await app.waitFor("Back again");
});
