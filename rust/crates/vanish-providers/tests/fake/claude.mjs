// Stands in for the user's claude program outside sessions. The file FAKE_CLAUDE names says what
// it prints; the file FAKE_SIGN_IN is the stored sign-in.
import { appendFileSync, existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const { FAKE_CLAUDE, FAKE_LOG, FAKE_SIGN_IN } = process.env;
const [command, action, ...rest] = process.argv.slice(2);
if (FAKE_LOG) appendFileSync(FAKE_LOG, `${JSON.stringify({ claude: process.argv.slice(2), folder: process.env.CLAUDE_CONFIG_DIR ?? null })}\n`);

const scenario = FAKE_CLAUDE ? JSON.parse(readFileSync(FAKE_CLAUDE, "utf8")) : {};
if (command === "--version") {
  const { stdout = "2.3.250 (Claude Code)\n", stderr = "", code = 0, never } = scenario.version ?? {};
  process.stdout.write(stdout);
  process.stderr.write(stderr);
  if (never) setInterval(() => {}, 1000);
  else process.exitCode = code;
} else if (command === "update") {
  const { stdout = "Updated\n", code = 0 } = scenario.update ?? {};
  process.stdout.write(stdout);
  process.exitCode = code;
} else if (command !== "auth") {
  process.exit(2);
} else if (action === "status") {
  console.log(JSON.stringify({ loggedIn: existsSync(FAKE_SIGN_IN) }));
  process.exitCode = existsSync(FAKE_SIGN_IN) ? 0 : 1;
} else if (action === "logout") {
  rmSync(FAKE_SIGN_IN, { force: true });
} else if (action === "login") {
  console.log("If the browser didn't open, visit: https://claude.ai/oauth/authorize?code=true");
  const succeed = () => {
    writeFileSync(FAKE_SIGN_IN, rest.join(" "));
    process.exit(0);
  };
  createInterface({ input: process.stdin }).once("line", (code) => (code === "the-code" ? succeed() : process.exit(1)));
  if (process.env.FAKE_BROWSER_SIGNS_IN && process.env.BROWSER !== "true") setTimeout(succeed, 200);
}
