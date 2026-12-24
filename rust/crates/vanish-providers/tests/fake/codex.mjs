// Stands in for the user's codex program: `--version` and `app-server`, answering as the
// scenario in FAKE_CODEX says. FAKE_LOG names a file that gets a line per start and request.
import { appendFileSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const say = (line) => process.env.FAKE_LOG && appendFileSync(process.env.FAKE_LOG, `${line}\n`);
const scenario = JSON.parse(readFileSync(process.env.FAKE_CODEX, "utf8"));
const [command] = process.argv.slice(2);
say(`start ${command}`);

if (command === "--version") {
  if (scenario.versionExit) process.exit(scenario.versionExit);
  process.stdout.write(scenario.versionOutput ?? "codex-cli 0.179.0\n");
  process.exit(0);
}
if (command === "update") {
  const { latest } = JSON.parse(readFileSync(process.env.FAKE_NPM, "utf8"));
  const versions = { versionOutput: `codex-cli ${latest}\n`, userAgent: `vanish/${latest} (test)` };
  writeFileSync(process.env.FAKE_CODEX, JSON.stringify({ ...scenario, ...versions }));
  process.exit(0);
}
if (scenario.exit) {
  process.stderr.write(scenario.exit.stderr ?? "");
  process.exit(scenario.exit.code);
}

const send = (message) => process.stdout.write(`${JSON.stringify(message)}\n`);
const signIn = process.env.FAKE_SIGN_IN;
const isSignedIn = () => {
  try {
    return readFileSync(signIn, "utf8");
  } catch {
    return undefined;
  }
};

function answer(method, params) {
  if (signIn) {
    if (method === "account/read") {
      const type = isSignedIn();
      return { account: type ? JSON.parse(type) : null, requiresOpenaiAuth: true };
    }
    if (method === "account/logout") {
      rmSync(signIn, { force: true });
      return {};
    }
    if (method === "account/login/start") {
      if (params.type === "apiKey") {
        if (params.apiKey !== "good-key") throw { code: -32000, message: `bad key ${params.apiKey}` };
        writeFileSync(signIn, JSON.stringify({ type: "apiKey" }));
        return { type: "apiKey" };
      }
      setTimeout(() => {
        if (scenario.signInFails) {
          send({ method: "account/login/completed", params: { loginId: "login-1", success: false, error: "denied" } });
          return;
        }
        const account = { type: "chatgpt", email: "someone@example.invalid", planType: "plus" };
        writeFileSync(signIn, JSON.stringify(account));
        send({ method: "account/login/completed", params: { loginId: "login-1", success: true, error: null } });
      }, scenario.signInAfter ?? 200);
      return params.type === "chatgpt"
        ? { type: "chatgpt", loginId: "login-1", authUrl: "https://auth.openai.com/oauth/authorize?x=1" }
        : { type: "chatgptDeviceCode", loginId: "login-1", userCode: "ABCD-1234", verificationUrl: "https://auth.openai.com/codex/device" };
    }
    if (method === "account/login/cancel") return { status: "canceled" };
  }
  const known = scenario.answers?.[method];
  if (known === undefined) throw { code: -32601, message: `unknown method ${method}` };
  if (known === "never") return undefined;
  if (known?.error) throw known.error;
  if (Array.isArray(known)) return known[params?.cursor ? Number(params.cursor) : 0];
  return known;
}

createInterface({ input: process.stdin })
  .on("line", (line) => {
    const { id, method, params } = JSON.parse(line);
    say(`${method} ${JSON.stringify(params ?? null)}`);
    if (id === undefined) return;
    if (method === "initialize") {
      const userAgent = scenario.userAgent ?? "vanish/0.179.0 (test)";
      send({ id, result: { userAgent, codexHome: process.env.CODEX_HOME ?? "", platformFamily: "test", platformOs: "test" } });
      return;
    }
    try {
      const result = answer(method, params);
      if (result !== undefined) send({ id, result });
    } catch (error) {
      send({ id, error });
    }
  })
  .on("close", () => {
    say("stop");
    process.exit(0);
  });
