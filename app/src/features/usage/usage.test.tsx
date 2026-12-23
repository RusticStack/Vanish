import { open, test } from "nsh/test";

test("the page shows", async () => {
  const app = await open("../../../App.tsx", {
    platform: "windows", width: 1100, height: 780,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }) },
  });
  await app.press("label:Usage");
  await app.waitFor("role:header[Usage]");
});
