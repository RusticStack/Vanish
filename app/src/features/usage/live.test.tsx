// Usage on a real server with one Claude account of invented transcripts. Without a server it is
// skipped, as a plain `nsh test` has none.
import { open, test } from "nsh/test";
import { Live } from "vanish-native";

const live = Live.fixtures() ? test.skip : test;

live(
  "what the server counted is shown, and an account is asked for its access",
  async () => {
    const app = await open("../../../App.tsx", { platform: "windows", width: 1360, height: 860, storage: { "vanish.settings": JSON.stringify({ introSeen: true }) } });
    await app.openWithUrl("vanish://usage");
    await app.waitFor("role:tab[Tokens]", { timeout: 60_000 });
    await app.press("role:tab[Tokens]");
    await app.waitFor("Show agent usage?", { timeout: 60_000 });
    await app.press("role:button[Allow]");
    await app.waitFor("Processed tokens", { timeout: 60_000 });
    console.log("USAGE", app.texts().join(" | "));
    await app.press("role:tab[Cost]");
    await app.waitFor("claude-sonnet-5-6", { timeout: 60_000 });
    console.log("COST", app.texts().join(" | "));
    await app.press("role:tab[Limits]");
    await app.wait(3000);
    console.log("LIMITS", app.texts().join(" | "));
  },
  300_000,
);
