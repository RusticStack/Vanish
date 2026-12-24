// Stands in for the programs codex, agy and claude:
// vendors.mjs <log> <name> <arguments of the program>.
// Writes how it was started and which conversation it opened to the log, and answers a prompt with
// "<name> heard <prompt>".
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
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

const say = (frame) => process.stdout.write(`${JSON.stringify(frame)}\n`);

function codex({ id, method, params }) {
  const answer = (result) => say({ id, result });
  if (method === "initialize") return answer({ userAgent: "vanish/0.170.0 (fake)" });
  if (method === "account/read") {
    const account = { type: "chatgpt", email: "nobody@example.invalid", planType: "plus" };
    return answer({ account, requiresOpenaiAuth: true });
  }
  if (method === "config/read") return answer({ config: {}, origins: {} });
  if (method === "model/list") return answer({ data: [], nextCursor: null });
  if (method === "skills/list") return answer({ data: [] });
  if (method === "thread/name/set") return answer({});
  if (["thread/start", "thread/resume", "thread/fork"].includes(method)) {
    note({ method, session: params.threadId ?? null, folder: params.cwd });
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
  if (method === "turn/start") {
    const { threadId } = params;
    const text = `codex heard ${params.input.map((part) => part.text).join("")}`;
    const turn = { id: "turn-1", items: [], status: "inProgress", error: null };
    const item = { type: "agentMessage", id: "item-1", text, phase: "final_answer" };
    answer({ turn });
    const tell = (name, own) => say({ method: name, params: { threadId, ...own } });
    tell("turn/started", { turn: { ...turn, startedAt: now() } });
    tell("item/started", { turnId: turn.id, item: { ...item, text: "" } });
    tell("item/completed", { turnId: turn.id, item });
    return tell("turn/completed", { turn: { ...turn, status: "completed", completedAt: now() } });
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
    note({ method, session: params.sessionId ?? null, folder: params.cwd });
    return answer(method === "session/resume" ? {} : { sessionId: `copy-of-${params.sessionId}` });
  }
  if (method === "session/prompt") {
    const { sessionId, prompt } = params;
    const text = `agy heard ${prompt.map((part) => part.text ?? "").join("")}`;
    const update = { sessionUpdate: "agent_message_chunk", content: { type: "text", text } };
    say({ jsonrpc: "2.0", method: "session/update", params: { sessionId, update } });
    return answer({ stopReason: "end_turn" });
  }
  if (id !== undefined) {
    const error = { code: -32601, message: `unknown method ${method}` };
    say({ jsonrpc: "2.0", id, error });
  }
}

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
} else if (program === "claude") {
  console.log(JSON.stringify({ loggedIn: true, email: "nobody@example.invalid" }));
} else {
  const serve = { codex, agy }[program];
  for await (const line of createInterface({ input: process.stdin })) {
    const frame = JSON.parse(line);
    // Answers to what was never asked do not matter here.
    if (frame.method) serve(frame);
  }
}
