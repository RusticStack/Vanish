import { open, test } from "nsh/test";

test("a long chat", async () => {
  const app = await open("./Bench.tsx", { platform: "windows", width: 1100, height: 780 });
  await app.waitFor("id:result", { timeout: 100_000 });
  await app.screenshot("C:/Projects/Vanish-port-audit/shots/chat/bench.png");
  console.log(app.texts("id:result").join("\n"));
}, 120_000);
