// Stands in for `agy acp`: one session that answers from `plan.json` in the folder VANISH_FAKE:
// { id, options, says: [text], updates: [update], asks (a permission request), writes: [path],
//   stop, error, hangs }. What it was sent goes to `frames.jsonl`.
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { createInterface } from "node:readline";

const folder = process.env.VANISH_FAKE;
const plan = JSON.parse(readFileSync(`${folder}/plan.json`, "utf8"));
const sessionId = plan.id ?? "11111111-2222-4333-8444-555555555555";
const options = plan.options ?? [];
const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
const update = (update) => send({ method: "session/update", params: { sessionId, update } });
const save = (path, text = "") => {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
};

let cwd;
let promptId;
const end = () => {
  if (plan.error) send({ id: promptId, error: plan.error });
  else if (!plan.hangs) send({ id: promptId, result: { stopReason: plan.stop ?? "end_turn" } });
};
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params, error } = JSON.parse(line);
  appendFileSync(`${folder}/frames.jsonl`, `${JSON.stringify({ method, params, error })}\n`);
  if (method === "initialize") {
    send({ id, result: { protocolVersion: 1, agentInfo: { name: "antigravity", version: "1" }, agentCapabilities: {}, authMethods: [] } });
  } else if (method === "session/new") {
    if (plan.signedOut) {
      send({ id, error: { code: -32000, message: "Authentication required" } });
      continue;
    }
    cwd = params.cwd;
    mkdirSync(`${cwd}/.agents/skills`, { recursive: true });
    mkdirSync(`${cwd}/.gemini`);
    const home = `${folder}/profile/antigravity-acp`;
    save(`${home}/conversations/${sessionId}.db`);
    save(`${home}/conversations/${sessionId}.db-wal`);
    save(`${home}/conversations/${sessionId}.meta`);
    save(`${home}/brain/${sessionId}/task.md`);
    save(`${home}/annotations/${sessionId}.pbtxt`);
    send({ id, result: { sessionId, configOptions: options } });
  } else if (method === "session/set_config_option") {
    const option = options.find((option) => option.id === params.configId);
    option.currentValue = params.value;
    send({ id, result: { configOptions: options } });
  } else if (method === "session/prompt") {
    promptId = id;
    for (const path of plan.writes ?? []) save(`${cwd}/${path}`);
    for (const text of plan.says ?? []) {
      update({ sessionUpdate: "agent_message_chunk", content: { type: "text", text } });
    }
    for (const next of plan.updates ?? []) update(next);
    if (plan.asks) send({ id: "ask", method: "session/request_permission", params: { sessionId, ...plan.asks } });
    else if (plan.reads) send({ id: "read", method: "fs/read_text_file", params: { sessionId, path: plan.reads } });
    else end();
  } else if (id === "read") {
    end();
  } else if (method === "session/cancel") {
    send({ id: promptId, result: { stopReason: "cancelled" } });
  }
}
