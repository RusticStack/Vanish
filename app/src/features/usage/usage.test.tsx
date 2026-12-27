import { expect, open, test } from "nsh/test";
import type { UsageLimitWindow } from "vanish-native";
import { dollars, duration, evenPercent, pace, percent, resets, scale, tokens } from "./words";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;

const start = async (choices: object = {}, sample: object = {}, width = 1360, more: object = {}) => {
  const app = await open("../../../App.tsx", {
    platform: "windows", width, height: 860,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true, ...more }), "vanish.usage": JSON.stringify(choices), "vanish.sample.usage": JSON.stringify(sample) },
  });
  await app.openWithUrl("vanish://usage");
  await app.waitFor("role:header[Usage]");
  return app;
};
type App = Awaited<ReturnType<typeof start>>;
const gone = (app: App, what: string) => app.waitUntil(() => !app.shows(what));

test("figures read as people write them", () => {
  expect([0, 0.004, 12.345, 1234.5, 1_234_567.891, -3.2].map(dollars)).toEqual(["$0.00", "$0.00", "$12.35", "$1,234.50", "$1,234,567.89", "-$3.20"]);
  expect([0, 999, 1000, 1234, 12_345, 123_456, 999_499, 999_999, 1_250_000, 31_000_000_000].map(tokens)).toEqual(["0", "999", "1K", "1.23K", "12.3K", "123K", "999K", "1M", "1.25M", "31B"]);
  expect([0, 0.0004, 0.5, 0.9996, 1].map(percent)).toEqual(["0.0%", "<0.1%", "50.0%", ">99.9%", "100.0%"]);
  expect([0, 20_000, 7 * MINUTE, 125 * MINUTE, 52 * HOUR].map(duration)).toEqual(["0m", "1m", "7m", "2h 5m", "2d 4h"]);
});

test("the ticks of a chart are round numbers above its peak", () => {
  expect(scale(0, 0.01)).toEqual({ max: 1, ticks: [0] });
  expect(scale(83, 0.01)).toEqual({ max: 100, ticks: [0, 50, 100] });
  expect(scale(41_000_000, 1).ticks).toEqual([0, 20_000_000, 40_000_000, 60_000_000]);
  expect(scale(4, 1)).toEqual({ max: 4, ticks: [0, 1, 2, 3, 4] });
  expect(scale(2, 1)).toEqual({ max: 2, ticks: [0, 1, 2] });
});

test("a limit knows whether it lasts until it starts over", () => {
  const now = 1_800_000_000_000;
  const window = (usedPercent: number, resetsAt: number | null, minutes: number | null = 300): UsageLimitWindow => ({ id: "a", label: "Session", usedPercent, resetsAt, minutes });
  // Half of the five hours are over.
  const half = now + 150 * MINUTE;
  expect(evenPercent(window(0, half), now)).toBe(50);
  expect([40, 47, 56].map((used) => pace(window(used, half), now))).toEqual(["under", "on", "ahead"]);
  expect([pace(window(40, null), now), pace(window(40, half, null), now)]).toEqual([null, null]);
  expect([resets(window(0, half), now), resets(window(0, now + 5000), now), resets(window(0, now), now), resets(window(0, null), now)]).toEqual(["Resets in 2h 30m", "Resets in a moment", "Resets now", null]);
});

test("the limits of each account stand on their own", async () => {
  const app = await start();
  await app.waitFor("role:group[Codex]");
  await app.waitFor("18% left");
  await app.waitFor("Claude Work");
  await app.press("role:button[Use reset]");
  await app.waitFor("This redeems one credit on your account and clears the current rate-limit windows. It cannot be undone.");
  await app.press("role:alertdialog[Use a reset for Codex?] >> role:button[Use reset]");
  await app.waitFor("Reset applied. Your windows have cleared.");
  await app.waitFor("1 reset banked");
});

test("limits can say what is used", async () => {
  const app = await start({}, {}, 1360, { usageLimitsShowUsed: true });
  await app.waitFor("82% used");
});

test("cost and tokens by model, day and account", async () => {
  const app = await start({ metric: "cost" });
  await app.waitFor("Daily cost");
  await app.waitFor("Cost by speed");
  await app.waitFor("claude-opus-5-6");
  await app.waitFor("Unpriced");
  await app.press("role:tab[Day]");
  await app.waitFor("role:table[Usage by time]");
  await app.press("role:tab[Account]");
  await app.waitFor("Night shift");
  await app.press("role:tab[24 hours]");
  await app.waitFor("Hourly cost");
  await app.press("role:tab[Chat]");
  await app.waitFor("Outside of chats");
  await app.press("role:button[Show 11 more]");
  await app.waitFor("Release 1 of the harbor service");
  await app.press("role:tab[Tokens]");
  await app.waitFor("Hourly processed tokens");
  await app.waitFor("Tokens by type");
  // The choices are there again the next time.
  expect(JSON.parse(app.storage()["vanish.usage"]!)).toEqual({ metric: "tokens", days: 1, hidden: [] });
});

test("providers and environments can be left out", async () => {
  const app = await start({ metric: "tokens" });
  await app.waitFor("gemini-4-pro");
  await app.press("role:button[Providers: All providers]");
  await app.press("role:checkbox[Antigravity]");
  await gone(app, "gemini-4-pro");
  await app.keyboard.press("escape");
  await app.waitFor("role:button[Providers: 2 providers]");
  await app.press("role:button[Environments: All environments]");
  await app.press("role:checkbox[This computer]");
  await app.waitFor("Select an environment to see usage.");
});

test("a model without a price gets one", async () => {
  const app = await start({ metric: "cost" });
  await app.press("role:button[/orchard-preview/]");
  await app.waitFor("15.6M tokens have no known price");
  await app.press("role:button[Set price]");
  await app.waitFor("role:header[Custom model prices]");
  await app.type("label:Input price for orchard-preview", "abc");
  await app.waitFor("Use non-negative numbers for prices.");
  await app.clear("label:Input price for orchard-preview");
  await app.type("label:Input price for orchard-preview", "1.5");
  await app.type("label:Output price for orchard-preview", "6");
  await app.press("role:button[Save changes]");
  await gone(app, "role:header[Custom model prices]");
  await app.press("role:button[Model prices]");
  await app.waitFor("orchard-preview");
});

test("prices that were refused stay, with the reason", async () => {
  const app = await start({ metric: "cost" }, { refuses: "The settings file is read only." });
  await app.press("role:button[Model prices]");
  await app.press("role:button[Reset price for gpt-6-mini to automatic]");
  await app.waitFor("Automatic pricing after saving");
  await app.press("role:button[Save changes]");
  await app.waitFor("Not saved · The settings file is read only.");
});

test("an account's files are read only when its owner allows it", async () => {
  const app = await start({ metric: "cost" }, { asks: true });
  await app.waitFor("Show agent usage?");
  expect(app.shows("Daily cost")).toBe(false);
  await app.press("role:switch[Night shift]");
  await app.press("role:switch[Night shift]");
  await app.press("role:button[Allow]");
  await app.waitFor("Daily cost");
});

test("every state says what it is", async () => {
  await (await start({ metric: "cost" }, { state: "loading" })).waitFor("label:Loading usage");
  await (await start({ metric: "cost" }, { state: "failed" })).waitFor("The usage files could not be read.");
  await (await start({ metric: "cost" }, { state: "none" })).waitFor("Connect an environment to see usage.");
  await (await start({ metric: "cost" }, { state: "quiet" })).waitFor("No activity in this window.");
  await (await start({}, { state: "quiet" })).waitFor("No provider on the selected environments reports subscription limits.");
  await (await start({ metric: "cost" }, { partial: true })).waitFor("Totals are partial while selected environments scan.");
});

test("keys change what is shown", async () => {
  const app = await start();
  await app.waitFor("role:group[Codex]");
  await app.keyboard.press("t");
  await app.waitFor("Daily processed tokens");
  await app.keyboard.press("ctrl+shift+1");
  await app.waitFor("Hourly processed tokens");
  await app.keyboard.press("c");
  await app.waitFor("Hourly cost");
  await app.keyboard.press("l");
  await app.waitFor("role:group[Codex]");
});
