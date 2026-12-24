// Stands in for the Agent SDK, as ../vendors.mjs does for the other programs. It starts the claude
// program only to leave a helper behind.
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { appendFileSync, existsSync } from "node:fs";
import { randomUUID } from "node:crypto";

async function* run(input, options, leave) {
  const { resume = null, forkSession = false, cwd, env } = options;
  const session_id = forkSession || !resume ? options.sessionId : resume;
  let opened = false;
  for await (const prompt of input) {
    if (!opened) {
      opened = true;
      const entry = {
        program: "claude",
        method: forkSession ? "fork" : resume ? "resume" : "new",
        session: resume,
        folder: cwd,
        home: env.CLAUDE_CONFIG_DIR ?? null,
        profile: env.USERPROFILE ?? env.HOME,
        executable: options.pathToClaudeCodeExecutable,
        orca: Object.keys(env).filter((name) => /^ORCA_/i.test(name)),
      };
      appendFileSync(globalThis.fakeLog, `${JSON.stringify(entry)}\n`);
      yield { type: "system", subtype: "init", session_id, cwd, model: options.model, tools: [], uuid: randomUUID() };
    }
    const { content } = prompt.message;
    const said = typeof content === "string" ? content : content.map((part) => part.text ?? "").join("");
    if (said.includes("Leave a helper")) leave(said);
    const text = `claude heard ${said}`;
    const message = { id: randomUUID(), role: "assistant", model: options.model, content: [{ type: "text", text }] };
    yield { type: "assistant", message, parent_tool_use_id: null, session_id, uuid: randomUUID() };
    yield { type: "result", subtype: "success", is_error: false, num_turns: 1, result: text, session_id, uuid: randomUUID() };
  }
}

const vendors = fileURLToPath(new URL("../vendors.mjs", import.meta.url));

export function query({ prompt, options }) {
  let program;
  const messages = run(prompt, options, (said) => {
    program = spawn(process.execPath, [vendors, globalThis.fakeLog, "claude", "--print"], { stdio: ["pipe", "ignore", "ignore"] });
    program.stdin.write(said);
  });
  messages.interrupt = async () => {};
  messages.setModel = async () => {};
  // Nobody is signed in while <log>.signed-out exists.
  const account = existsSync(`${globalThis.fakeLog}.signed-out`) ? { tokenSource: "none" } : undefined;
  messages.initializationResult = async () => ({ commands: [], models: [], agents: [], account });
  messages.reloadSkills = async () => ({ skills: [] });
  messages.reloadPlugins = async () => ({ plugins: [] });
  messages.close = () => {
    program?.stdin.end();
    messages.return();
  };
  return messages;
}

export async function getSessionMessages(sessionId) {
  const uuid = randomUUID();
  return [{ type: "user", uuid, session_id: sessionId, message: { role: "user", content: "Earlier" } }];
}
export async function renameSession() {}
export async function resolveSettings() {
  return { effective: {}, sources: [] };
}
