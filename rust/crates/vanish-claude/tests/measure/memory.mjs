// Memory of the worker process with zero, one and four sessions of the real SDK, each driving
// the fake claude. Run: node tests/measure/memory.mjs <runtime> [sdk-entry]
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const [runtime = "node", entry] = process.argv.slice(2);
const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const temp = mkdtempSync(join(tmpdir(), "vanish-claude-memory-"));
const fixture = here("../../../../../apps/server/testkit/fixtures/claude_background_subagent_lifecycle/claude_transcript.ndjson");

function memory(pid) {
  if (process.platform === "win32") {
    const script = `$p = Get-Process -Id ${pid}; "$($p.WorkingSet64) $($p.PrivateMemorySize64)"`;
    const [resident, own] = execFileSync("powershell", ["-NoProfile", "-Command", script]).toString().trim().split(" ");
    return { resident: Number(resident), own: Number(own) };
  }
  const status = readFileSync(`/proc/${pid}/status`, "utf8");
  const kib = (name) => Number(new RegExp(`^${name}:\\s+(\\d+)`, "m").exec(status)[1]) * 1024;
  return { resident: kib("VmRSS"), own: kib("RssAnon") };
}

async function measure(sessions) {
  const worker = spawn(runtime, [here("../../worker/worker.mjs")], {
    stdio: ["pipe", "pipe", "inherit"],
    env: { ...process.env, ...(entry ? { VANISH_SDK_ENTRY: entry } : {}) },
  });
  let lines = 0;
  worker.stdout.on("data", (data) => (lines += data.toString().split("\n").length - 1));
  const send = (frame) => worker.stdin.write(`${JSON.stringify(frame)}\n`);
  for (let session = 1; session <= sessions; session++) {
    const env = { ...process.env, CLAUDE_CONFIG_DIR: temp, FAKE_MESSAGES: fixture, FAKE_ARGS: join(temp, "args") };
    const options = {
      pathToClaudeCodeExecutable: here("./claude.mjs"),
      env,
      cwd: temp,
      model: "a-model",
      includePartialMessages: true,
      systemPrompt: { type: "preset", preset: "claude_code" },
      mcpServersDelivery: "initialize",
      mcpServers: { ours: { type: "http", url: "http://127.0.0.1:1/mcp", headers: { Authorization: "Bearer not-on-argv" } } },
    };
    // Credit for more than the recording holds: nothing is held back.
    const limits = { credit: 1 << 30, backlogBytes: 32 << 20, lineBytes: 64 << 20 };
    send({ op: "open", session, options, ...limits });
    send({ op: "prompt", session, message: { type: "user", message: { role: "user", content: "hi" }, parent_tool_use_id: null } });
  }
  await new Promise((resolve) => setTimeout(resolve, 6000));
  const used = memory(worker.pid);
  const args = sessions > 0 ? readFileSync(join(temp, "args"), "utf8") : "[]";
  worker.stdin.end();
  await new Promise((resolve) => worker.once("exit", resolve));
  return { sessions, frames: lines, ...used, args };
}

let args;
for (const sessions of [0, 1, 4]) {
  const result = await measure(sessions);
  const mib = (bytes) => (bytes / 1024 / 1024).toFixed(1);
  console.log(`${runtime} ${entry ?? "root"} sessions=${sessions} frames=${result.frames} resident=${mib(result.resident)} private=${mib(result.own)} MiB`);
  if (sessions > 0) args = result.args;
}
console.log("claude command line:", args);
rmSync(temp, { recursive: true, force: true });
