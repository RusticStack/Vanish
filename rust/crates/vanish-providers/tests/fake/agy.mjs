// Stands in for Google's agy: `--version`, `acp` and `acp --login`. The file FAKE_SIGN_IN is the
// stored sign-in; without it, each folder has its own. FAKE_LOG names a file that gets a line per
// start and request.
import { appendFileSync, existsSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

const { FAKE_LOG } = process.env;
const say = (line) => FAKE_LOG && appendFileSync(FAKE_LOG, `${line}\n`);
const words = process.argv.slice(2);
const option = (name) => words[words.indexOf(name) + 1];
const FAKE_SIGN_IN = process.env.FAKE_SIGN_IN ?? join(option("--gemini-dir"), option("--app-data-dir"), "signed-in");
say(`start ${words.join(" ")}`);
const lines = createInterface({ input: process.stdin });
if (!process.env.AGY_CLI_DISABLE_AUTO_UPDATE) say("may update itself");
if (words.includes("--version")) {
  // Its first start fails, as one does that takes too long.
  if (process.env.FAKE_COLD && !existsSync(process.env.FAKE_COLD)) {
    writeFileSync(process.env.FAKE_COLD, "");
    process.exit(1);
  }
  console.log(process.env.FAKE_VERSION ?? "1.5.30");
  process.exit(0);
}
if (words.includes("--login")) {
  const query = "response_type=code&state=abc&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback";
  console.log(`Open this link:\nhttps://accounts.google.com/o/oauth2/auth?${query}`);
  lines.once("line", (code) => {
    if (code === "good-code") writeFileSync(FAKE_SIGN_IN, "");
    process.exit(code === "good-code" ? 0 : 1);
  });
} else {
  const levels = { "gemini-a": ["low", "high"], "gemini-b": [] };
  let model = "gemini-a";
  const select = (id, category, currentValue, values) => ({
    id, name: id, category, type: "select", currentValue, options: values.map((value) => ({ value, name: value.toUpperCase() })),
  });
  const options = () => [
    select("model", "model", model, Object.keys(levels)),
    ...(levels[model].length ? [select("thinking", "thought_level", "high", levels[model])] : []),
  ];
  const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
  lines.on("line", (line) => {
    const { id, method, params } = JSON.parse(line);
    say(method);
    const answers = {
      initialize: () => ({
        protocolVersion: 1,
        agentInfo: { name: "antigravity", version: "agy_acp_server_1.5.30" },
        agentCapabilities: { loadSession: true, auth: { logout: {} } },
        authMethods: [{ id: "oauth-personal", name: "Sign in with Google" }],
      }),
      "session/new": () => {
        if (!existsSync(FAKE_SIGN_IN)) throw { code: -32000, message: "Authentication required" };
        const availableCommands = [{ name: "plan", description: "Make a plan" }];
        send({ method: "session/update", params: { sessionId: "s", update: { sessionUpdate: "available_commands_update", availableCommands } } });
        return { sessionId: "s", configOptions: options() };
      },
      "session/set_config_option": () => {
        model = params.value;
        return { configOptions: options() };
      },
      logout: () => {
        rmSync(FAKE_SIGN_IN, { force: true });
        return {};
      },
    };
    if (id === undefined) return;
    try {
      send({ id, result: answers[method]() });
    } catch (error) {
      send({ id, error: error.code ? error : { code: -32601, message: String(error) } });
    }
  });
  lines.on("close", () => process.exit(0));
}
