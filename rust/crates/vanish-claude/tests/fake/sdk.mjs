// Stands in for the Agent SDK. With VANISH_REPLAY set it plays one query of a recorded
// transcript; without it, it behaves as VANISH_SCRIPT says. It starts no program.
import { readFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";

const marker = (what) => ({ type: what });

async function* replay(input, options) {
  const { env } = options;
  const entries = readFileSync(env.VANISH_REPLAY, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
  const opens = entries.flatMap((entry, i) => (entry.frame?.type === "query.open" ? [i] : []));
  const at = opens[Number(env.VANISH_SEGMENT)];
  for (const [key, want] of Object.entries(entries[at].frame.options)) {
    // The worker hands settings over as a file.
    const got =
      key === "settings" && typeof options[key] === "string"
        ? JSON.parse(readFileSync(options[key], "utf8"))
        : options[key];
    if (!isDeepStrictEqual(got, want)) {
      yield marker(`mismatch: option ${key} is ${JSON.stringify(got)}`);
    }
  }
  let permission;
  for (const entry of entries.slice(at + 1)) {
    const { frame } = entry;
    if (entry.type === "runtime_exit") break;
    if (entry.type === "expect_outbound") {
      if (frame.type === "query.open") break;
      // The adapter finding the subagent's earlier thread among its own records.
      if (frame.type === "subagent.lookup") continue;
      if (frame.type === "prompt.offer") {
        yield marker("replay_prompt");
        const { value } = await input.next();
        if (!isDeepStrictEqual(value, frame.message)) yield marker("mismatch: prompt");
      } else if (frame.type === "query.interrupt") {
        const interrupted = new Promise((resolve) => (input.onInterrupt = resolve));
        yield marker("replay_interrupt");
        await interrupted;
      } else if (frame.type === "permission.response") {
        const result = await permission;
        if (!isDeepStrictEqual(result, frame.result)) {
          yield marker(`mismatch: permission ${JSON.stringify(result)}`);
        }
      } else {
        yield marker(`mismatch: unknown entry ${frame.type}`);
      }
    } else if (frame.type === "permission.request") {
      permission = options.canUseTool(frame.toolName, frame.input, {
        ...frame.options,
        signal: new AbortController().signal,
      });
    } else if (frame.type !== "subagent.found") {
      yield frame;
    }
  }
  // Tells a test that nothing more follows, so it need not wait to find out.
  yield marker("replay_done");
}

// Each prompt is a command; see tests/host.rs.
async function* scripted(input, options) {
  for (;;) {
    const { value, done } = await input.next();
    if (done) return;
    const { content } = value.message;
    const [command, ...rest] = (typeof content === "string" ? content : content.at(-1).text).split(" ");
    const argument = rest.join(" ");
    if (command === "env") {
      yield result(options.env[argument] ?? "<unset>");
    } else if (command === "started-as") {
      // How this query was asked to begin.
      const { sessionId, resume, forkSession, cwd } = options;
      yield result(JSON.stringify({ sessionId, resume, forkSession, cwd, configDir: options.env.CLAUDE_CONFIG_DIR, taskList: options.env.CLAUDE_CODE_TASK_LIST_ID }));
    } else if (command === "settings") {
      // Where the settings were handed over, and what is there.
      yield result(JSON.stringify([options.settings, readFileSync(options.settings, "utf8")]));
    } else if (command === "pid") {
      yield result(String(process.pid));
    } else if (command === "crash") {
      process.exit(3);
    } else if (command === "throw") {
      throw new Error("the query failed");
    } else if (command === "flood") {
      // Messages nobody asked for, as fast as they can be made: `flood <count> <bytes each>`.
      const [count, bytes] = rest.map(Number);
      for (let i = 0; i < count; i += 1) yield { type: "brand_new_message", text: "x".repeat(bytes) };
    } else if (command === "mcp-closed") {
      // The server is closed by the time our reply arrives.
      const server = options.mcpServers[argument].instance;
      const transport = {
        send: async () => {
          throw new Error("Transport is closed");
        },
      };
      await server.connect(transport);
      transport.onmessage({ jsonrpc: "2.0", id: 1, method: "tools/list" });
      yield result("asked");
    } else if (command === "silent") {
      // A program that never says anything.
      await new Promise(() => {});
    } else if (command === "serve") {
      // Starts a command that runs on after the turn.
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "default" };
      yield call("toolu_s", "Bash", { command: "serve", run_in_background: true });
      yield { type: "system", subtype: "task_started", task_id: "b1", tool_use_id: "toolu_s", task_type: "local_bash", description: "serve" };
      yield returned("toolu_s", "running in the background");
      yield result("serving");
    } else if (command === "long") {
      // A command that ends only once it is moved to the background; the message that waited
      // on it is read then.
      const moved = new Promise((resolve) => (input.onBackground = resolve));
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "default" };
      yield call("toolu_l", "Bash", { command: "sleep 600" });
      const id = await moved;
      yield returned(id, "moved to the background");
      await input.next();
      yield result(`moved ${id}`);
    } else if (command === "wake") {
      // Schedules a wakeup for the time given, ends the turn, then goes on by itself.
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "default" };
      yield call("toolu_w", "ScheduleWakeup", { delaySeconds: 60 });
      yield returned("toolu_w", "scheduled", { scheduledFor: Number(argument) });
      yield result("asleep");
      const awake = { type: "text", text: "awake" };
      yield { type: "assistant", uuid: `w${argument}`, parent_tool_use_id: null, message: { id: `m${argument}`, model: "c-model", content: [awake] } };
      yield result("awake");
    } else if (command === "hang") {
      // A request that is never answered.
      yield { type: "system", subtype: "status", status: "requesting" };
      await new Promise(() => {});
    } else if (command === "suggest") {
      yield result("done");
      // Predicted after the result, where the session was started to ask for it.
      if (options.promptSuggestions) yield { type: "prompt_suggestion", suggestion: "Run the tests" };
    } else if (command === "switch") {
      yield { type: "system", subtype: "model_refusal_fallback", uuid: "f1", level: "warning", content: "Switched model.", original_model: "claude-sonnet-4-6", fallback_model: "claude-haiku-4-5" };
      yield result("done");
    } else if (command === "plan") {
      // Enters plan mode by itself and stays there.
      input.mode = "plan";
      yield { type: "system", subtype: "status", status: null, permissionMode: "plan" };
      yield result("planned");
    } else if (command === "mode") {
      yield result(input.mode ?? options.permissionMode);
    } else if (command === "held") {
      yield result("done");
      yield { type: "system", subtype: "peer_message_hold", hold_id: "h1", state: "held", cause: "mode-mismatch", from_name: "reviewer" };
    } else if (command === "pane") {
      // A mod holds the turn until the user acts in its pane.
      yield { type: "system", subtype: "ui_panes", focus_requested_id: "p1", panes: [{ id: "p1", plugin: "gatekeeper" }] };
      await new Promise(() => {});
    } else if (command === "dropped") {
      // A prompt reported done without ever being started on.
      yield { type: "command_lifecycle", command_uuid: value.uuid, state: "completed" };
    } else if (command === "as-root") {
      options.stderr("--dangerously-skip-permissions cannot be used with root/sudo privileges for security reasons\n");
      throw new Error("Claude Code process exited with code 1");
    } else if (command === "init") {
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "default" };
      yield result("started");
    } else if (command === "agent") {
      const launch = { type: "tool_use", id: "toolu_a", name: "Agent", input: { model: "inherit" } };
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "default" };
      yield { type: "assistant", uuid: "a1", parent_tool_use_id: null, message: { id: "m1", content: [launch] } };
      yield { type: "system", subtype: "task_started", task_id: "t1", tool_use_id: "toolu_a", description: "Look" };
      yield { type: "assistant", uuid: "a2", parent_tool_use_id: "toolu_a", message: { id: "m2", model: "c-model", content: [{ type: "text", text: "seen" }] } };
      yield { type: "system", subtype: "task_notification", task_id: "t1", status: "completed", summary: "seen" };
      yield result("done");
    } else if (command === "limit") {
      yield { type: "rate_limit_event", rate_limit_info: { status: "rejected", rateLimitType: "seven_day_overage_included" } };
      yield result("limited");
    } else if (command === "odd") {
      yield { type: "brand_new_message" };
      yield { type: "system", subtype: "brand_new_subtype" };
      yield result("done");
    } else if (command === "ask") {
      const signal = new AbortController().signal;
      const reply = await options.canUseTool(argument, { questions: [{ question: "Which?", options: [{ label: "A" }] }], plan: "1. do it" }, { toolUseID: "toolu_1", signal });
      yield result(JSON.stringify(reply));
    } else if (command === "mcp") {
      const server = options.mcpServers[argument].instance;
      const transport = {
        send: async (message) => (transport.answer = message),
        answered: () => transport.answer,
      };
      await server.connect(transport);
      transport.onmessage({ jsonrpc: "2.0", id: 1, method: "tools/list" });
      while (!transport.answer) await new Promise((resolve) => setTimeout(resolve, 5));
      yield result(JSON.stringify(transport.answer));
    } else {
      yield result(argument);
    }
  }
}

function call(id, name, input) {
  const block = { type: "tool_use", id, name, input };
  return { type: "assistant", uuid: `a-${id}-${Math.random()}`, parent_tool_use_id: null, message: { id: `m-${id}`, model: "c-model", content: [block] } };
}

function returned(id, content, output) {
  const block = { type: "tool_result", tool_use_id: id, content };
  return { type: "user", uuid: `u-${id}-${Math.random()}`, parent_tool_use_id: null, message: { role: "user", content: [block] }, tool_use_result: output };
}

function result(text) {
  return { type: "result", subtype: "success", is_error: false, num_turns: 1, result: text, uuid: `r-${Math.random()}` };
}

export function query({ prompt, options }) {
  const input = prompt[Symbol.asyncIterator]();
  const run = options.env.VANISH_REPLAY ? replay(input, options) : scripted(input, options);
  run.interrupt = async () => input.onInterrupt?.();
  run.backgroundTasks = async (id) => {
    input.onBackground?.(id);
    return true;
  };
  run.setModel = async (model) => ({ model });
  run.setPermissionMode = async (mode) => (input.mode = mode);
  run.initializationResult = async () => ({
    commands: [{ name: "init", description: "Set up", argumentHint: "" }],
    models: [],
    agents: [],
  });
  run.reloadSkills = async () => ({ skills: [{ name: "tidy", description: "Tidies", argumentHint: "<path>" }] });
  run.reloadPlugins = async () => ({ plugins: [{ name: "p", path: "/plugins/p", version: "1.0.0" }] });
  run.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET = async () => ({
    rate_limits: { model_scoped: [{ display_name: "Fable", utilization: 40 }] },
  });
  run.close = () => void run.return();
  return run;
}

// Session functions read the account from the environment of their process.
export async function getSessionMessages(sessionId, options) {
  return [{ sessionId, dir: options.dir, configDir: process.env.CLAUDE_CONFIG_DIR }];
}
export async function forkSession() {
  return { sessionId: "forked" };
}
export async function renameSession() {}
export async function resolveSettings() {
  if (!process.env.CLAUDE_CONFIG_DIR?.endsWith("auto-off")) return { effective: {}, sources: [] };
  const settings = { disableAutoMode: "disable" };
  return { effective: settings, sources: [{ source: "user", settings }] };
}
export async function getSubagentMessages() {
  // A recorded transcript names the call the subagent was launched by.
  if (!process.env.VANISH_REPLAY) return [];
  const found = readFileSync(process.env.VANISH_REPLAY, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line).frame)
    .find((frame) => frame?.type === "subagent.found");
  return found ? [{ parent_tool_use_id: found.toolUseId }] : [];
}
