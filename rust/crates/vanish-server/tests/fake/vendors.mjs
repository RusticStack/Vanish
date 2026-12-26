// Stands in for the programs codex, agy and claude:
// vendors.mjs <log> <name> <arguments of the program>.
// Writes how it was started and which conversation it opened to the log, and answers a prompt with
// "<name> heard <prompt>". Claude answers nothing while <log>.hold exists, and every prompt to agy
// fails while <log>.broken does.
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { appendFileSync, existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { text } from "node:stream/consumers";

const [, , log, program, ...argv] = process.argv;
const now = () => Math.floor(Date.now() / 1000);

const note = (opened) =>
  appendFileSync(
    log,
    `${JSON.stringify({
      program,
      argv,
      cwd: process.cwd(),
      home: process.env.CODEX_HOME ?? null,
      profile: process.env.USERPROFILE ?? process.env.HOME,
      orca: Object.keys(process.env).filter((name) => /^ORCA_/i.test(name)),
      ...opened,
    })}\n`,
  );

/** Told to, it leaves a program behind that ignores the end of its input, as some MCP servers do. */
function leave(said) {
  if (!said.includes("Leave a helper")) return;
  const helper = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { detached: true, stdio: ["pipe", "ignore", "ignore"] });
  helper.once("spawn", () => note({ helper: helper.pid }));
}

const say = (frame) => process.stdout.write(`${JSON.stringify(frame)}\n`);

/** The server's own tools, as the thread was given them. */
let tools;
let turns = 0;

/** Behind a socket file the tools are a program to start. It ends when nobody writes any more. */
async function askProgram(message) {
  const program = spawn(tools.command, tools.args, { env: tools.env, stdio: ["pipe", "pipe", "inherit"] });
  const ended = new Promise((done) => program.once("exit", done));
  program.stdin.write(`${message}\n`);
  const { value } = await createInterface({ input: program.stdout })[Symbol.asyncIterator]().next();
  program.stdin.end();
  return { status: `ended with ${await ended}`, answer: value };
}

async function use(name, args) {
  const body = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } });
  if (tools.command) return note({ method: name, ...(await askProgram(body)) });
  const response = await fetch(tools.url, {
    method: "POST",
    headers: {
      ...tools.http_headers,
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
    },
    body,
  });
  note({ method: name, status: response.status, answer: await response.text() });
}

/** Hears the user's answer to codex's question. */
let asked;
/** Ends codex's turn early. */
let stop;

/** What codex says of the account in its folder: `{ signedOut, models }` in fake.json there. */
function account() {
  const folder = process.env.CODEX_HOME ?? join(process.env.USERPROFILE ?? process.env.HOME, ".codex");
  const file = join(folder, "fake.json");
  return existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {};
}

/** What codex finds in a project's folder. */
function skillsOf(folder) {
  const roots = [".codex", ".agents"].map((name) => join(folder, name, "skills")).filter(existsSync);
  return roots.flatMap((root) =>
    readdirSync(root).map((name) => ({ name, description: `Does ${name}`, path: join(root, name, "SKILL.md"), scope: "repo", enabled: true })),
  );
}

function codex({ id, method, params }) {
  const answer = (result) => say({ id, result });
  if (method === "initialize") return answer({ userAgent: "vanish/0.170.0 (fake)" });
  if (method === "account/read") {
    const signedIn = { type: "chatgpt", email: "nobody@example.invalid", planType: "plus" };
    return answer({ account: account().signedOut ? null : signedIn, requiresOpenaiAuth: true });
  }
  if (method === "config/read") return answer({ config: {}, origins: {} });
  if (method === "model/list") {
    const { models = [] } = account();
    const common = { defaultReasoningEffort: "medium", supportedReasoningEfforts: [] };
    const data = models.map((model, index) => ({ model, displayName: model, isDefault: index === 0, ...common }));
    return answer({ data, nextCursor: null });
  }
  if (method === "skills/list") return answer({ data: (params.cwds ?? []).map((cwd) => ({ cwd, skills: skillsOf(cwd), errors: [] })) });
  if (method === "thread/name/set") return answer({});
  if (["thread/start", "thread/resume", "thread/fork"].includes(method)) {
    note({ method, session: params.threadId ?? null, folder: params.cwd, model: params.model });
    tools = Object.values(params.config ?? {}).find((server) => server?.command || (server?.url && server.http_headers));
    const thread = {
      id: method === "thread/resume" ? params.threadId : `copy-of-${params.threadId}`,
      createdAt: now(),
      updatedAt: now(),
      status: { type: "idle" },
      cwd: params.cwd,
      turns: [],
    };
    const model = params.model ?? "gpt-test";
    return answer({ thread, model, modelProvider: "openai", cwd: params.cwd });
  }
  if (method === "turn/interrupt") {
    answer({});
    return stop();
  }
  if (method === "turn/start") {
    const { threadId } = params;
    const text = `codex heard ${params.input.map((part) => part.text).join("")}`;
    // As Codex's, unique across restarts of the program.
    const number = `${process.pid}-${++turns}`;
    const turn = { id: `turn-${number}`, items: [], status: "inProgress", error: null };
    const item = { type: "agentMessage", id: `item-${number}`, text, phase: "final_answer" };
    answer({ turn });
    leave(text);
    const tell = (name, own) => say({ method: name, params: { threadId, ...own } });
    tell("turn/started", { turn: { ...turn, startedAt: now() } });
    tell("item/started", { turnId: turn.id, item: { ...item, text: "" } });
    tell("item/completed", { turnId: turn.id, item });
    const complete = () => tell("turn/completed", { turn: { ...turn, status: "completed", completedAt: now() } });
    stop = () => tell("turn/completed", { turn: { ...turn, status: "interrupted", completedAt: now() } });
    // The turn goes on until it is stopped.
    const target = text.match(/Give this to (\w+)/)?.[1];
    if (target) {
      return void use("delegate_task", { task: "Count to three", title: "Counting", target: { providerInstanceId: target } });
    }
    const goesOn = text.includes("Hold on");
    const call = text.match(/Use (\w+) (\{.*\})/);
    if (call) {
      const used = use(call[1], JSON.parse(call[2]));
      return void (goesOn ? used : used.then(complete));
    }
    if (goesOn) return;
    if (text.includes("Ask me first")) {
      const options = ["Big", "Small"].map((label) => ({ label, description: label }));
      const questions = [{ id: "size", header: "Size", question: "Which size?", options }];
      asked = ({ answers }) => {
        const told = { ...item, id: "item-2", text: `codex was told ${answers.size.answers.join()}` };
        tell("item/started", { turnId: turn.id, item: { ...told, text: "" } });
        tell("item/completed", { turnId: turn.id, item: told });
        complete();
      };
      return say({ id: "ask-1", method: "item/tool/requestUserInput", params: { threadId, turnId: turn.id, itemId: "ask-1", isBlocking: true, questions } });
    }
    return complete();
  }
  if (id !== undefined) say({ id, error: { code: -32601, message: `unknown method ${method}` } });
}

function agy({ id, method, params }) {
  const answer = (result) => say({ jsonrpc: "2.0", id, result });
  if (method === "initialize") {
    return answer({
      protocolVersion: 1,
      agentInfo: { name: "antigravity", version: "agy_acp_server_1.5.30" },
      agentCapabilities: { loadSession: true, sessionCapabilities: { resume: {}, fork: {} } },
      authMethods: [{ id: "oauth-personal", name: "Sign in with Google" }],
    });
  }
  if (method === "session/resume" || method === "session/fork" || method === "session/new") {
    const session = params.sessionId ?? null;
    const sessionId = {
      "session/new": randomUUID(),
      "session/fork": `copy-of-${session}`,
      "session/resume": session,
    }[method];
    note({ method, session, folder: params.cwd, opened: sessionId });
    return answer(method === "session/resume" ? {} : { sessionId });
  }
  if (method === "session/prompt") {
    const { sessionId, prompt } = params;
    const text = existsSync(`${log}.broken`)
      ? "Agent execution terminated due to error."
      : `agy heard ${prompt.map((part) => part.text ?? "").join("")}`;
    leave(text);
    const update = { sessionUpdate: "agent_message_chunk", content: { type: "text", text } };
    say({ jsonrpc: "2.0", method: "session/update", params: { sessionId, update } });
    return answer({ stopReason: "end_turn" });
  }
  if (id !== undefined) {
    const error = { code: -32601, message: `unknown method ${method}` };
    say({ jsonrpc: "2.0", id, error });
  }
}

// The test decides when the account is known.
while (program === "claude" && existsSync(`${log}.hold`)) await new Promise((done) => setTimeout(done, 20));

// `codex exec`: says "Fake <field>" for every text that is asked for.
async function writeText() {
  const file = (flag) => argv[argv.indexOf(flag) + 1];
  const schema = JSON.parse(readFileSync(file("--output-schema"), "utf8"));
  note({ fields: Object.keys(schema.properties), prompt: await text(process.stdin) });
  const say = ([field, { type }]) => [field, type === "boolean" ? false : `Fake ${field}`];
  const answer = Object.fromEntries(Object.entries(schema.properties).map(say));
  writeFileSync(file("--output-last-message"), JSON.stringify(answer));
}

if (argv.includes("--version")) {
  console.log({ codex: "codex-cli 0.170.0", agy: "1.5.30", claude: "2.2.50 (Claude Code)" }[program]);
} else if (program === "codex" && argv.includes("exec")) {
  await writeText();
} else if (program === "codex" && argv.includes("mcp")) {
  console.log("[]");
} else if (program === "claude" && argv.includes("--print")) {
  process.stdin.once("end", () => process.exit());
  leave(await new Promise((heard) => process.stdin.once("data", (said) => heard(String(said)))));
} else if (program === "claude") {
  console.log(JSON.stringify({ loggedIn: true, email: "nobody@example.invalid" }));
} else {
  const serve = { codex, agy }[program];
  for await (const line of createInterface({ input: process.stdin })) {
    const frame = JSON.parse(line);
    // Answers to what was never asked do not matter here.
    if (frame.method) serve(frame);
    else if (frame.id === "ask-1") asked(frame.result);
  }
}
