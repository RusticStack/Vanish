// Stands in for the user's claude program in the sign-in tests. FAKE_STATE names a folder.
import { appendFileSync, existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

const [, , command, action, flag] = process.argv;
const state = process.env.FAKE_STATE;
const signedIn = join(process.env.CLAUDE_CONFIG_DIR ?? state, "signed-in");

appendFileSync(join(state, "calls"), `${action} ${flag ?? ""} ${process.env.CLAUDE_CONFIG_DIR ?? "-"}\n`);
if (command !== "auth") process.exit(2);
if (action === "status") {
  console.log(JSON.stringify({ loggedIn: existsSync(signedIn), email: "nobody@example.invalid" }));
  process.exit(existsSync(signedIn) ? 0 : 1);
} else if (action === "logout") {
  rmSync(signedIn, { force: true });
} else if (action === "login") {
  console.log("Opening browser to sign in…");
  console.log("If the browser didn't open, visit: \u001b[4mhttps://claude.ai/oauth/authorize?code=true\u001b[0m");
  const succeed = () => {
    writeFileSync(signedIn, readFileSync(join(state, "calls"), "utf8"));
    process.exit(0);
  };
  createInterface({ input: process.stdin }).once("line", (code) => {
    if (code !== "the-code") process.exit(1);
    succeed();
  });
  // Stands for the browser on this machine handing the sign-in back; the real program only
  // opens one when nothing told it not to.
  if (process.env.FAKE_BROWSER_SIGNS_IN && process.env.BROWSER !== "true") setTimeout(succeed, 200);
}
