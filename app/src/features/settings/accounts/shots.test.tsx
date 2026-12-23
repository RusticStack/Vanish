import { open, test } from "nsh/test";

// Pictures for looking at, taken only when a folder is named: SHOTS=C:/… nsh test … --target windows --headless
const folder = process.env.SHOTS;

test("pictures of the providers page", async () => {
  if (!folder) return;
  const app = await open("./test-app.tsx", {
    width: 1280, height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }) },
  });
  await app.openWithUrl("vanish://settings/providers");
  await app.waitFor("role:header[Providers]");
  await app.wait(300);
  await app.screenshot(`${folder}/providers.png`);
});
