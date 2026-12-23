import { open, test, type OpenOptions } from "nsh/test";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) => open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: settled, ...options });
const SHOTS = "C:/Projects/Vanish-port-audit/shots/sidebar";

test("a script added in the panel is there to run, and limits open to their windows", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Add project script]");
  await app.type("label:Name", "Dev server");
  await app.type("label:Command", "npm run dev");
  await app.press("role:button[Save]");
  await app.waitFor("role:button[Run Dev server]");
  await app.press("role:button[Claude limits]");
  await app.waitFor("5h");
  await app.screenshot(`${SHOTS}/thread-panel.png`);
});
