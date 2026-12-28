// screens-test.mjs leaves the marker of an interrupted run in an otherwise empty log folder.
import { open, test } from "nsh/test";

test("after an unclean end the app says so and offers the log", async () => {
  const app = await open("../../App.tsx", {
    width: 1280,
    height: 800,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }) },
  });
  await app.waitFor("Vanish did not close normally last time");
  await app.waitFor("role:button[Open log]");
  await app.screenshot(".nsh/test/native-recovery.png");
  // Pressing Open log on the Windows host launches another program.
  await app.press("role:button[Dismiss]");
  await app.waitFor("role:button[Open log]", { state: "gone" });
});
