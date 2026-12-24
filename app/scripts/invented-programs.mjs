// Puts the invented programs of the vendors into a folder for VANISH_FAKE_PROGRAMS:
//   node scripts/invented-programs.mjs <rust/crates/vanish-providers/tests> <folder>
// Codex is signed in at first, the others are not. Each account keeps its own sign-in.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const [tests, folder] = process.argv.slice(2);
const put = (name, text, mode) => writeFileSync(join(folder, name), text, mode ? { mode } : undefined);
const scenario = (provider, name) =>
  JSON.parse(readFileSync(join(tests, `fixtures/${provider}-scenarios.json`), "utf8")).find((item) => item.name === name);
const fake = (name) => JSON.stringify(pathToFileURL(join(tests, "fake", name)).href);
const inHours = (hours) => Date.now() + hours * 3_600_000;
for (const name of ["signed-in", "claude-worker"]) mkdirSync(join(folder, name), { recursive: true });

const claude = scenario("claude", "max plan");
claude.usage.rate_limits.five_hour = { utilization: 63, resets_at: new Date(inHours(2.5)).toISOString() };
claude.usage.rate_limits.seven_day = { utilization: 18, resets_at: new Date(inHours(80)).toISOString() };
put("claude.json", JSON.stringify(claude));
put("claude-signed-out.json", JSON.stringify(scenario("claude", "signed out")));

const { scenario: codex } = scenario("codex", "chatgpt");
const { primary, secondary } = codex.answers["account/rateLimits/read"].rateLimits;
Object.assign(primary, { usedPercent: 41, resetsAt: Math.round(inHours(3) / 1000) });
Object.assign(secondary, { usedPercent: 22, resetsAt: Math.round(inHours(90) / 1000) });
put("codex.json", JSON.stringify({ ...codex, signInAfter: 500 }));

put(
  "accounts.mjs",
  `import { createHash } from "node:crypto";
export const at = (file) => ${JSON.stringify(folder.replaceAll("\\", "/"))} + "/" + file;
/** The file that is the sign-in of the account with this folder. */
export function signIn(name, own) {
  const usual = !own || /[\\\\/]\\.(claude|codex)[\\\\/]?$/.test(own);
  return at("signed-in/" + name + (usual ? "" : "-" + createHash("sha1").update(own).digest("hex").slice(0, 8)));
}
`,
);
put(
  "start.mjs",
  `import { at, signIn } from "./accounts.mjs";
const [name] = process.argv.splice(2, 1);
process.env.FAKE_CLAUDE = at("claude.json");
process.env.FAKE_CODEX = at("codex.json");
process.env.FAKE_SIGN_IN = signIn(name, { claude: process.env.CLAUDE_CONFIG_DIR, codex: process.env.CODEX_HOME }[name]);
await import({ claude: ${fake("claude.mjs")}, codex: ${fake("codex.mjs")}, agy: ${fake("agy.mjs")} }[name]);
`,
);
put("signed-in/codex", JSON.stringify({ type: "chatgpt", email: "someone@example.invalid", planType: "plus" }));
put(
  "claude-worker/sdk.mjs",
  `import { existsSync } from "node:fs";
import { query as ask } from ${fake("sdk.mjs")};
import { at, signIn } from "../accounts.mjs";
export function query({ options, ...rest }) {
  const isSignedIn = existsSync(signIn("claude", options.env.CLAUDE_CONFIG_DIR));
  const env = { ...options.env, FAKE_CLAUDE: at(isSignedIn ? "claude.json" : "claude-signed-out.json") };
  return ask({ ...rest, options: { ...options, env } });
}
`,
);
put(
  "claude-worker/worker.mjs",
  `import { registerHooks } from "node:module";
const sdk = new URL("./sdk.mjs", import.meta.url).href;
registerHooks({
  resolve: (specifier, context, next) => (specifier === "@anthropic-ai/claude-agent-sdk" ? { url: sdk, shortCircuit: true } : next(specifier, context)),
});
await import(${JSON.stringify(pathToFileURL(join(tests, "../../vanish-claude/worker/worker.mjs")).href)});
`,
);

// Node.js by its full path: the accounts' own PATH holds these programs and nothing else.
const names = ["claude", "codex", "agy"];
if (process.platform === "win32") {
  // Real programs: Vanish does not start Claude Code by a launcher script it does not know.
  put(
    "start.rs",
    `fn main() {
    let program = std::env::current_exe().unwrap();
    let mut node = std::process::Command::new(env!("NODE"));
    node.arg(program.with_file_name("start.mjs")).arg(program.file_stem().unwrap());
    let status = node.args(std::env::args_os().skip(1)).status().unwrap();
    std::process::exit(status.code().unwrap_or(1));
}
`,
  );
  execFileSync("rustc", ["--edition=2024", "-o", join(folder, "claude.exe"), join(folder, "start.rs")], { env: { ...process.env, NODE: process.execPath }, stdio: "inherit" });
  for (const name of names.slice(1)) copyFileSync(join(folder, "claude.exe"), join(folder, `${name}.exe`));
} else {
  for (const name of names) put(name, `#!/bin/sh\nexec "${process.execPath}" "${join(folder, "start.mjs")}" ${name} "$@"\n`, 0o755);
}
