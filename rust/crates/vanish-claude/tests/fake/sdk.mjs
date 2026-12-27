// Stands in for the Agent SDK. With VANISH_REPLAY set it plays one query of a recorded
// transcript; without it, each prompt is a command.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, readFileSync } from "node:fs";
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
  const recorded = Object.entries(entries[at].frame.options);
  // Three were recorded with a read-only sandbox, which the app does not set: a list of tools that
  // needed no question.
  const readOnly = recorded.some(([key, want]) => key === "tools" && Array.isArray(want));
  for (const [key, want] of recorded) {
    if (readOnly && (key === "tools" || key === "allowedTools" || want === "dontAsk")) continue;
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
      const { sessionId, resume, resumeSessionAt, forkSession, cwd } = options;
      yield result(JSON.stringify({ sessionId, resume, resumeSessionAt, forkSession, cwd, configDir: options.env.CLAUDE_CONFIG_DIR, taskList: options.env.CLAUDE_CODE_TASK_LIST_ID }));
    } else if (command === "settings") {
      // Where the settings were handed over, and what is there.
      yield result(JSON.stringify([options.settings, readFileSync(options.settings, "utf8")]));
    } else if (command === "pid") {
      yield result(String(process.pid));
    } else if (command === "program") {
      // Starts what the real one starts for a session, and tells its id.
      const program = spawn(process.execPath, ["-e", "setInterval(() => {}, 60_000)"], { stdio: "ignore" });
      await once(program, "spawn");
      yield result(String(program.pid));
    } else if (command === "crash") {
      process.exit(3);
    } else if (command === "throw") {
      throw new Error("the query failed");
    } else if (command === "flood") {
      // Messages nobody asked for, as fast as they can be made: `flood <count> <bytes each>`.
      const [count, bytes] = rest.map(Number);
      for (let i = 0; i < count; i += 1) yield { type: "brand_new_message", text: "x".repeat(bytes) };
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
    } else if (command === "refused") {
      // Two calls made together, of which the program refuses the first; then, in the next
      // request, the calls named by the prompt; then the end.
      const request = (n) => ({ type: "stream_event", uuid: `q${n}`, parent_tool_use_id: null, event: { type: "message_start", message: { id: `q${n}`, model: "c-model", usage: { input_tokens: 10 } } } });
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "auto" };
      yield request(1);
      yield call("toolu_p", "Bash", { command: "git push" });
      yield { type: "system", subtype: "permission_denied", tool_name: "Bash", tool_use_id: "toolu_p", decision_reason_type: "classifier", decision_reason: "Pushes to main", message: "Permission for this action was denied. IMPORTANT: You may try another way." };
      yield call("toolu_q", "Bash", { command: "git status" });
      yield refused("toolu_p", "Permission for this action was denied.");
      yield returned("toolu_q", "clean");
      yield request(2);
      for (const name of rest) {
        yield call(`toolu_${name}`, name, {});
        yield returned(`toolu_${name}`, "done");
      }
      yield result("I could not push.");
    } else if (command === "full") {
      // A conversation that fills the context: `once` compacting helps, `late` it fills up after
      // the first request, `stuck` it cannot be compacted, `always` that does not help.
      if (input.compacted === argument && argument !== "always") {
        yield result("answered");
        continue;
      }
      input.full = argument;
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "default" };
      if (argument === "late") yield { type: "stream_event", uuid: "q", parent_tool_use_id: null, event: { type: "message_start", message: { id: "q", model: "c-model", usage: { input_tokens: 10 } } } };
      yield { type: "assistant", uuid: `f-${Math.random()}`, parent_tool_use_id: null, error: "invalid_request", message: { id: "f", model: "<synthetic>", content: [{ type: "text", text: "Prompt is too long" }] } };
      yield { ...result("Prompt is too long"), is_error: true, terminal_reason: "prompt_too_long" };
    } else if (command === "/compact") {
      yield { type: "system", subtype: "status", status: "compacting", uuid: `c-${Math.random()}` };
      const helps = input.full !== "stuck";
      if (helps) input.compacted = input.full;
      yield { type: "system", subtype: "status", status: null, compact_result: helps ? "success" : "failed" };
      if (helps) yield { type: "system", subtype: "compact_boundary", uuid: "b", compact_metadata: { trigger: "manual", pre_tokens: 200_000, post_tokens: 5000 } };
      yield { ...result(""), local_command: "compact" };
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
    } else if (command === "agents") {
      // A subagent that says something, runs a command and starts one of its own, beside a task
      // of the program itself.
      const child = (tool, agent, content) => ({ type: "assistant", uuid: `c-${agent}`, parent_tool_use_id: tool, agent_id: agent, message: { id: `m-${agent}`, model: "c-model", content } });
      const said = (text) => (options.forwardSubagentText ? [{ type: "text", text }] : []);
      const task = (subtype, id, more) => ({ type: "system", subtype, task_id: id, ...more });
      const usage = (total_tokens, tool_uses) => ({ usage: { total_tokens, tool_uses, duration_ms: 1000 } });
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "default" };
      yield call("toolu_a", "Agent", { description: "Look" });
      yield task("task_started", "t1", { tool_use_id: "toolu_a", description: "Look", subagent_type: "Explore", prompt: "Look around" });
      yield task("task_started", "t3", { tool_use_id: "toolu_x", description: "Housekeeping", ambient: true });
      const run = { type: "tool_use", id: "toolu_ls", name: "Bash", input: { command: "ls" } };
      yield child("toolu_a", "t1", [...said("Looking."), run]);
      yield task("task_progress", "t1", { description: "Running ls", subagent_type: "Explore", last_tool_name: "Bash", ...usage(1200, 1) });
      yield { ...returned("toolu_ls", "a.txt"), parent_tool_use_id: "toolu_a", agent_id: "t1" };
      yield task("task_started", "t2", { tool_use_id: "toolu_b", parent_task_id: "t1", description: "Look deeper", subagent_type: "general-purpose" });
      yield task("task_notification", "t2", { status: "completed", summary: "Nothing there.", ...usage(300, 0) });
      yield task("task_notification", "t3", { status: "completed", ambient: true });
      yield task("task_notification", "t1", { status: "completed", summary: "One file.", ...usage(3400, 2) });
      yield result("done");
    } else if (command === "delegate") {
      // A subagent starts a command of its own and stops until that has ended; then the turn ends.
      const bash = { type: "tool_use", id: "toolu_b", name: "Bash", input: { command: "test", run_in_background: true } };
      yield { type: "system", subtype: "init", session_id: "s1", permissionMode: "default" };
      yield call("toolu_a", "Agent", { description: "Test", prompt: "Run the tests", run_in_background: true });
      yield running([agentTask]);
      yield { type: "system", subtype: "task_started", ...agentTask, tool_use_id: "toolu_a", prompt: "Run the tests" };
      yield returned("toolu_a", [{ type: "text", text: "Async agent launched successfully." }]);
      yield { type: "assistant", uuid: "a2", parent_tool_use_id: "toolu_a", message: { id: "m2", model: "c-model", content: [bash] } };
      yield running([agentTask, ownTask]);
      yield { type: "system", subtype: "task_started", ...ownTask, tool_use_id: "toolu_b", owned_by_subagent: true };
      yield { type: "assistant", uuid: "a3", parent_tool_use_id: "toolu_a", message: { id: "m3", model: "c-model", content: [{ type: "text", text: "The tests run." }] } };
      yield { type: "system", subtype: "task_notification", task_id: "t1", tool_use_id: "toolu_a", status: "completed", summary: "The tests run." };
      yield running([ownTask], ["t1"]);
      yield result("delegated");
    } else if (command === "tests-end") {
      // The command of that subagent ends, which wakes it.
      yield { type: "system", subtype: "task_notification", task_id: "b1", tool_use_id: "toolu_b", status: "completed", summary: "Tests" };
      yield running([], ["t1"]);
      yield running([agentTask]);
      yield { type: "system", subtype: "task_started", ...agentTask, tool_use_id: "toolu_a" };
      yield { type: "assistant", uuid: "a4", parent_tool_use_id: "toolu_a", message: { id: "m4", model: "c-model", content: [{ type: "text", text: "All passed." }] } };
      yield { type: "system", subtype: "task_notification", task_id: "t1", tool_use_id: "toolu_a", status: "completed", summary: "All passed." };
      yield running([]);
      yield result("done");
    } else if (command === "stop-subagent") {
      // It is stopped while it waits, and its command with it.
      yield running([ownTask]);
      yield { type: "system", subtype: "task_updated", task_id: "t1", patch: { status: "killed" } };
      yield { type: "system", subtype: "task_notification", task_id: "b1", tool_use_id: "toolu_b", status: "stopped", summary: "Tests" };
      yield running([]);
      yield result("done");
    } else if (command === "odd") {
      yield { type: "brand_new_message" };
      yield { type: "system", subtype: "brand_new_subtype" };
      yield result("done");
    } else if (command === "ask") {
      const signal = new AbortController().signal;
      const reply = await options.canUseTool(argument, { questions: [{ question: "Which?", options: [{ label: "A" }] }], plan: "1. do it" }, { toolUseID: "toolu_1", signal });
      yield result(JSON.stringify(reply));
    } else {
      yield result(argument);
    }
  }
}

const agentTask = { task_id: "t1", task_type: "local_agent", description: "Test" };
const ownTask = { task_id: "b1", task_type: "local_bash", description: "Tests", parent_task_id: "t1" };

function running(tasks, waiting) {
  return { type: "system", subtype: "background_tasks_changed", tasks, waiting_task_ids: waiting };
}

function call(id, name, input) {
  const block = { type: "tool_use", id, name, input };
  return { type: "assistant", uuid: `a-${id}-${Math.random()}`, parent_tool_use_id: null, message: { id: `m-${id}`, model: "c-model", content: [block] } };
}

function returned(id, content, output) {
  const block = { type: "tool_result", tool_use_id: id, content };
  return { type: "user", uuid: `u-${id}-${Math.random()}`, parent_tool_use_id: null, message: { role: "user", content: [block] }, tool_use_result: output };
}

function refused(id, content) {
  const message = returned(id, content);
  message.message.content[0].is_error = true;
  return message;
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
  run.getContextUsage = async ({ detail }) => {
    if (detail !== "summary") throw new Error("this asks the network");
    const category = (id, name, tokens, kind = "used") => ({ id, name, tokens, kind });
    return {
      categories: [category("memory_files", "Memory files", 100), category("messages", "Messages", 900), category("free_space", "Free space", 399000, "free")],
      totalTokens: 1000,
      maxTokens: 400000,
      memoryFiles: [{ path: "/work/CLAUDE.md", type: "Project", tokens: 100 }],
      mcpTools: [],
    };
  };
  run.setPermissionMode = async (mode) => (input.mode = mode);
  run.close = () => void run.return();
  return run;
}

// Session functions read the account from the environment of their process.
export async function getSessionMessages(sessionId, options) {
  // A stored conversation, where the test wrote one.
  const history = process.env.VANISH_HISTORY;
  if (history && existsSync(history)) return JSON.parse(readFileSync(history, "utf8"));
  if (process.env.VANISH_REPLAY) return recorded().filter((frame) => frame?.type === "assistant");
  return [{ sessionId, dir: options.dir, configDir: process.env.CLAUDE_CONFIG_DIR }];
}
export async function forkSession(sessionId, { upToMessageId }) {
  // The messages of a copy have new ids.
  if (sessionId.startsWith("copy of")) throw new Error(`Message ${upToMessageId} not found in session ${sessionId}`);
  return { sessionId: `copy of ${sessionId} until ${upToMessageId}` };
}
export async function renameSession() {}
function recorded() {
  const lines = readFileSync(process.env.VANISH_REPLAY, "utf8").split("\n").filter(Boolean);
  return lines.map((line) => JSON.parse(line).frame);
}
export async function resolveSettings() {
  if (!process.env.CLAUDE_CONFIG_DIR?.endsWith("auto-off")) return { effective: {}, sources: [] };
  const settings = { disableAutoMode: "disable" };
  return { effective: settings, sources: [{ source: "user", settings }] };
}
export async function getSubagentMessages() {
  // A recorded transcript names the call the subagent was launched by.
  if (!process.env.VANISH_REPLAY) return [];
  const found = recorded().find((frame) => frame?.type === "subagent.found");
  return found ? [{ parent_tool_use_id: found.toolUseId }] : [];
}
