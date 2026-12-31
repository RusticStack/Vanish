import { expect, open, test } from "nsh/test";

const start = () => open("./first-app.tsx", { platform: "windows", width: 412, height: 915,
  safeArea: { top: 32, bottom: 24, left: 0, right: 0 },
  storage: { "vanish.settings": JSON.stringify({ introSeen: true }) } });

test("first start offers the computer without saving it until tapped", async () => {
  const app = await start();
  await app.waitFor("role:button[Connect to Studio PC]");
  expect(app.shows("role:button[Privacy policy]")).toBe(true);
  expect(app.value("id:computer")).toBe("");
  expect(app.shows("Turn on notifications")).toBe(false);
  await app.press("role:button[Look again]");
  await app.waitFor("100.72.11.5");
  await app.press("role:button[Connect to Studio PC]");
  await app.waitFor("Turn on notifications");
  expect(app.shows("Which computer runs your agents?")).toBe(false);
});

test("manual input keeps its port and can go back to discovery", async () => {
  const app = await start();
  const choice = "role:button[Connect to Studio PC]";
  await app.waitFor(choice);
  await app.type("id:computer", "studio-pc");
  await app.waitFor(choice, { state: "gone" });
  await app.clear("id:port");
  await app.type("id:port", "9100");
  await app.clear("id:computer");
  await app.waitFor(choice);
  expect(app.value("id:port")).toBe("9100");
  await app.type("id:computer", "studio-pc");
  await app.press("role:button[Connect]");
  await app.waitFor("Turn on notifications");
});
