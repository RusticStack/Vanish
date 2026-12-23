import * as Effect from "effect/Effect";

import { at, item, other, run, thread } from "./seeds.ts";

interface World {
  readonly root: string;
  readonly repo: string;
  readonly project: (id: string, over?: any) => Effect.Effect<void>;
  readonly seed: (events: any[]) => Effect.Effect<void>;
  readonly caller: (threadId: string, instance?: string, subagent?: boolean) => Effect.Effect<void>;
  readonly raw: (note: string, body: any, headers: Record<string, string>) => Effect.Effect<void>;
  readonly list: (as: string, headers?: Record<string, string>) => Effect.Effect<void>;
  readonly call: (
    tool: string,
    args: any,
    options?: { as?: string; advance?: string; during?: any; headers?: Record<string, string> },
  ) => Effect.Effect<any>;
}
interface Scenario {
  readonly name: string;
  readonly settings?: any;
  readonly workflows?: any;
  readonly run: (world: World) => Effect.Effect<void, any, any>;
}

const scenario = (name: string, run: (world: World) => Generator<any, any, any>, rest: any = {}): Scenario => ({
  name,
  ...rest,
  run: (world) => Effect.gen(() => run(world)),
});

/** One project and a live calling thread. */
function* live(world: World, over: any = {}): Generator<any, any, any> {
  yield* world.project("project:recorded");
  yield* world.seed([
    thread("thread:caller", { title: "The caller", ...over }),
    run("thread:caller", 1, { answer: "First answer." }),
    run("thread:caller", 2, { status: "running" }),
  ]);
  yield* world.caller("thread:caller", over.providerInstanceId ?? "codex");
}

const auth = { authorization: "Bearer token:thread:caller" };
const initialize = (protocolVersion: string, id: number | string = 1) => ({
  jsonrpc: "2.0",
  id,
  method: "initialize",
  params: { protocolVersion, capabilities: {}, clientInfo: { name: "recorder", version: "1.0.0" } },
});
const stateless = (method: string, params: any = {}, id = 1) => ({
  jsonrpc: "2.0",
  id,
  method,
  params: {
    ...params,
    _meta: {
      "io.modelcontextprotocol/protocolVersion": "2026-07-28",
      "io.modelcontextprotocol/clientCapabilities": {},
      "io.modelcontextprotocol/clientInfo": { name: "recorder", version: "1.0.0" },
    },
  },
});
const modern = (method: string, name?: string) => ({
  ...auth,
  "mcp-protocol-version": "2026-07-28",
  "mcp-method": method,
  ...(name === undefined ? {} : { "mcp-name": name }),
});

export const scenarios: ReadonlyArray<Scenario> = [
  scenario("protocol", function* (world) {
    yield* live(world);
    yield* world.raw("initialize 2025-06-18", initialize("2025-06-18"), auth);
    yield* world.raw("initialize unknown version", initialize("2099-01-01", "text-id"), auth);
    yield* world.raw("initialize 2025-03-26", initialize("2025-03-26"), auth);
    yield* world.raw("no token", initialize("2025-06-18"), {});
    yield* world.raw("unknown token", initialize("2025-06-18"), { authorization: "Bearer nope" });
    yield* world.raw("other scheme", initialize("2025-06-18"), { authorization: "Basic nope" });
    yield* world.raw("lower case scheme", initialize("2025-06-18"), { authorization: "bearer token:thread:caller" });
    yield* world.raw("origin", initialize("2025-06-18"), { ...auth, origin: "https://example.com" });
    yield* world.raw("accept only json", initialize("2025-06-18"), { ...auth, accept: "application/json" });
    yield* world.raw("not json", "{", auth);
    yield* world.raw("batch", [initialize("2025-06-18")], auth);
    yield* world.raw("no session", { jsonrpc: "2.0", id: 2, method: "tools/list" }, auth);
    yield* world.raw("discover", stateless("server/discover"), modern("server/discover"));
    yield* world.raw("stateless notification", { jsonrpc: "2.0", method: "notifications/roots/list_changed", params: {} }, modern("notifications/roots/list_changed"));
    yield* world.raw("stateless unknown method", stateless("nothing/here"), modern("nothing/here"));
    yield* world.raw("stateless ping", stateless("ping"), modern("ping"));
    yield* world.raw(
      "stateless call",
      stateless("tools/call", { name: "task_status", arguments: { taskId: "nope" } }),
      modern("tools/call", "task_status"),
    );
    yield* world.raw(
      "stateless call, header names another tool",
      stateless("tools/call", { name: "task_status", arguments: { taskId: "nope" } }),
      modern("tools/call", "delegate_task"),
    );
    yield* world.raw(
      "stateless unknown tool",
      stateless("tools/call", { name: "nope", arguments: {} }),
      modern("tools/call", "nope"),
    );
    yield* world.list("thread:caller");
    yield* world.list("thread:caller", { "x-t3-direct-tools": "1" });
    yield* world.list("thread:caller", { "x-t3-tool-exposure": "deferred-proxy" });
    yield* world.call("nope", {});
    yield* world.call("task_status", {});
    yield* world.call("task_status", { taskId: 1 });
    yield* world.call("task_status", { taskId: "x", extra: 1, "and more": 2 });
    yield* world.call("t3_thread_wait", { threadId: "thread:caller", timeout: 5 });
    yield* world.call("t3_submit_output", { a: 1, b: 1, c: 1, d: 1, e: 1, f: 1, g: 1 });
    yield* world.call("t3_thread_read", { threadId: "thread:caller", view: "nothing" });
    yield* world.call("t3_thread_read", { threadId: "thread:caller", limit: 0 });
    yield* world.call("t3_thread_read", { threadId: "thread:caller", limit: null, view: null });
    const proxy = { "x-t3-tool-exposure": "deferred-proxy" };
    yield* world.call("tool_search", { query: "remind me later" }, { headers: proxy });
    yield* world.call("tool_search", { query: "task_status" }, { headers: proxy });
    yield* world.call("tool_search", { query: "thread" }, { headers: proxy });
    yield* world.call("tool_search", { query: "zzzz" }, { headers: proxy });
    yield* world.call("tool_search", { query: "" }, { headers: proxy });
    yield* world.call("tool_call", { name: "task_status", arguments: { taskId: "x", toolSummary: "s" } }, { headers: proxy });
    yield* world.call("tool_call", { name: "task_status", arguments: { task: "x" } }, { headers: proxy });
    yield* world.call("tool_call", { name: "tool_search", arguments: {} }, { headers: proxy });
    yield* world.call("tool_call", { name: "nope", arguments: {} }, { headers: proxy });
    yield* world.call("tool_call", { arguments: {} }, { headers: proxy });
    yield* world.call("tool_call", { name: "task_status", arguments: "x" }, { headers: proxy });
    yield* world.call("tool_call", { name: "task_status", args: {} }, { headers: proxy });
  }),

  scenario("read", function* (world) {
    yield* live(world);
    yield* world.project("project:other", { workspaceRoot: world.root });
    yield* world.seed([
      thread("thread:done", { title: "Finished work", branch: "feature" }),
      run("thread:done", 1, { prompt: "Do the work", answer: "It is done. ".repeat(60) }),
      item("thread:done", 110, "run:thread:done:1", { type: "reasoning", text: "Thinking about it.", streaming: false }),
      item("thread:done", 120, "run:thread:done:1", {
        type: "command_execution",
        title: "Bash",
        input: "ls -la",
        output: "a.txt\n",
        exitCode: 0,
      }),
      item("thread:done", 130, "run:thread:done:1", {
        type: "file_change",
        fileName: "a.txt",
        additions: 2,
        deletions: 1,
      }),
      item("thread:done", 140, "run:thread:done:1", { type: "error", title: "Broken", failure: { class: "unknown", message: "It broke.", code: null, retryable: null } }),
      run("thread:done", 2, { status: "failed", prompt: "And more" }),
      run("thread:done", 3, { prompt: "Again", answer: "Again done." }),
      thread("thread:limited", { title: "Limited", runtimeMode: "approval-required", interactionMode: "plan" }),
      run("thread:limited", 1, { status: "running" }),
      thread("thread:other", { title: "Elsewhere", projectId: "project:other" }),
      thread("thread:archived", { title: "Old", archivedAt: at }),
      thread("thread:settled", { title: "Settled", settledOverride: "settled", settledAt: at }),
      thread("thread:child", {
        title: "Child",
        lineage: { rootThreadId: "thread:done", parentThreadId: "thread:done", relationshipToParent: "subagent" },
      }),
    ]);
    yield* world.caller("thread:limited");
    for (const args of [
      {},
      { allProjects: true, limit: 3 },
      { projectId: "project:other" },
      { projectId: "project:none" },
      { statuses: ["running"] },
      { titleContains: "FIN" },
      { archived: true },
      { settled: true },
      { settled: false, limit: 2 },
      { includeSubagents: true, limit: 2, cursor: 2 },
      { limit: 1000 },
      { clientRequestId: "none" },
    ])
      yield* world.call("t3_thread_list", args);
    for (const args of [
      { threadId: "thread:done" },
      { threadId: "thread:done", view: "activity", limit: 3 },
      { threadId: "thread:done", view: "activity", afterPosition: 2, limit: 100 },
      { threadId: "thread:done", beforePosition: 4, limit: 2 },
      { threadId: "thread:done", runLimit: 1, maxCharsPerItem: 20 },
      { threadId: "thread:done", itemId: "item:answer:run:thread:done:1", textOffset: 500 },
      { threadId: "thread:done", itemId: "item:none" },
      { threadId: "thread:done", textOffset: 5 },
      { threadId: "thread:none" },
      { threadId: "thread:caller" },
      { threadId: "thread:archived" },
      { threadId: "environment:recorded" },
      { threadId: "t3-thread://v2/environment%3Arecorded/thread%3Adone" },
      { threadId: "thread_thread:done" },
    ])
      yield* world.call("t3_thread_read", args);
    for (const args of [
      { threadId: "thread:done" },
      { threadId: "thread:done", runId: "run:thread:done:1" },
      { threadId: "thread:done", runId: "run:none" },
      { threadId: "thread:other" },
      { threadId: "thread:none" },
      { threadId: "thread:done", timeoutMs: 0 },
      { threadId: "thread:done", timeoutMs: 100000 },
      { threadId: "thread:done", untilDelegatedWorkSettled: true },
      { threadId: "thread:done", untilOutput: true },
    ])
      yield* world.call("t3_thread_wait", args);
    yield* world.call("t3_thread_wait", { threadId: "thread:limited", timeoutMs: 5000 }, { advance: "6 seconds" });
    yield* world.call("t3_thread_wait", { threadId: "thread:limited" }, { advance: "31 seconds" });
    yield* world.call("t3_thread_search", { query: "work" });
    yield* world.call("t3_thread_search", { query: "work", limit: 1, projectId: "project:recorded" });
    yield* world.call("t3_thread_search", { query: "  " });
    yield* world.call("t3_project_list", {});
    yield* world.call("t3_project_list", { limit: 1 });
    yield* world.call("t3_project_list", { limit: 1, cursor: 1 });
    yield* world.call("t3_project_read", { projectId: "project:recorded" });
    yield* world.call("t3_project_read", { projectId: "project:none" });
    yield* world.call("orchestrator_capabilities", {});
    yield* world.call("orchestrator_capabilities", { search: "mini" });
    yield* world.call("orchestrator_capabilities", { search: "nothing like it" });
    yield* world.call("orchestrator_capabilities", { refresh: true });
    yield* world.call("orchestrator_capabilities", {}, { as: "thread:limited" });
    yield* world.call("t3_environment_read", {});
    yield* world.call("t3_mcp_servers_read", {});
    yield* world.call("t3_mcp_servers_read", { projectId: "project:recorded" });
    yield* world.call("list_scheduled_tasks", {});
    yield* world.call("t3_worktree_status", {});
    yield* world.call("t3_worktree_list", {});
    yield* world.call("t3_worktree_list", { query: "feat", limit: 1 });
    yield* world.call("t3_worktree_list", { threadId: "thread:other" });
    yield* world.call("list_thread_pull_requests", {});
    yield* world.call("t3_queue", { action: "list" });
    yield* world.call("t3_pending_request", { action: "list" });
    yield* world.call("t3_workflow", { action: "list" });
    yield* world.call("t3_thread_transfer", { action: "status", threadId: "thread:done" });
  }),

  scenario("tasks", function* (world) {
    yield* live(world);
    const one = yield* world.call("delegate_task", {
      task: "Look at the parser.\nThen report.",
      title: "Parser",
      role: "research",
      clientRequestId: "one",
    });
    yield* world.call("delegate_task", {
      task: "Look at the parser.\nThen report.",
      title: "Parser",
      role: "research",
      clientRequestId: "one",
    });
    yield* world.call("task_status", { taskId: one.taskId });
    yield* world.call("t3_thread_read", { threadId: one.childThreadId });
    yield* world.call("t3_thread_list", { includeSubagents: true });
    yield* world.call("delegate_task", {
      task: "Use Claude",
      target: { providerInstanceId: "claudeAgent", model: "claude-model-3" },
      runtimeMode: "auto",
      interactionMode: "plan",
      clientRequestId: "two",
    });
    yield* world.call("delegate_task", {
      task: "Options",
      target: { model: "gpt-5.4", options: { reasoningEffort: "high" } },
      clientRequestId: "three",
    });
    for (const args of [
      { task: "  ", clientRequestId: "bad-1" },
      { task: "x", target: { providerInstanceId: "nope" }, clientRequestId: "bad-2" },
      { task: "x", target: { providerInstanceId: "claude_off" }, clientRequestId: "bad-3" },
      { task: "x", target: { providerInstanceId: "antigravity" }, clientRequestId: "bad-4" },
      { task: "x", target: { model: "nope" }, clientRequestId: "bad-5" },
      { task: "x", target: { driverKind: "claudeAgent" }, clientRequestId: "by-driver" },
      { task: "x", target: { model: "claude-model-1" }, clientRequestId: "by-model" },
      { task: "x", target: { model: "gpt-5.4", options: { nope: true } }, clientRequestId: "bad-6" },
      { task: "x", mode: "async", timeoutMs: 5, clientRequestId: "bad-7" },
      { task: "x", target: "{\"model\":\"gpt-5.4-mini\"}", clientRequestId: "as-text" },
    ])
      yield* world.call("delegate_task", args);
    yield* world.call(
      "delegate_task",
      { task: "Wait for it", mode: "wait", timeoutMs: 2000, clientRequestId: "waited" },
      { advance: "3 seconds" },
    );
    yield* world.call("task_status", { taskId: "node:none" });
    yield* world.call("task_cancel", { taskId: one.taskId, reason: "Not needed.", clientRequestId: "cancel-one" });
    yield* world.call("task_cancel", { taskId: one.taskId, reason: "Not needed.", clientRequestId: "cancel-one" });
    yield* world.call("task_status", { taskId: one.taskId });
    yield* world.call("task_cancel", { taskId: "node:none" });
    yield* world.call("create_threads", {
      threads: [
        { prompt: "First thread", title: "One" },
        { prompt: "Second thread", target: { providerInstanceId: "claudeAgent" }, runtimeMode: "auto" },
        { title: "Empty one" },
      ],
      clientRequestId: "batch",
    });
    yield* world.call("create_threads", {
      threads: [
        { prompt: "First thread", title: "One" },
        { prompt: "Second thread", target: { providerInstanceId: "claudeAgent" }, runtimeMode: "auto" },
        { title: "Empty one" },
      ],
      clientRequestId: "batch",
    });
    yield* world.call("create_threads", { threads: [], clientRequestId: "none" });
    yield* world.call("create_threads", { threads: [{}], clientRequestId: "blank" });
    yield* world.call("create_threads", {
      threads: [{ prompt: "x", target: { projectId: "project:none" } }],
      clientRequestId: "no-project",
    });
    yield* world.call("t3_workflow_stop", { threadId: "thread:caller", subagentId: "node:none" });
    yield* world.call("t3_submit_output", { json: "{\"a\":1}" });
    yield* world.call("send_to_user", { message: "Hello." });
  }),

  scenario("limited", function* (world) {
    yield* live(world, { runtimeMode: "auto", interactionMode: "default" });
    yield* world.seed([
      thread("thread:above", { title: "Above" }),
      run("thread:above", 1, { answer: "Done." }),
      thread("thread:same", { title: "Same", runtimeMode: "auto" }),
      run("thread:same", 1, { answer: "Done." }),
      thread("thread:idle", { title: "Idle", runtimeMode: "auto" }),
      run("thread:idle", 1, { answer: "Done." }),
    ]);
    yield* world.caller("thread:idle");
    yield* world.call("delegate_task", { task: "x", runtimeMode: "full-access", clientRequestId: "up" });
    yield* world.call("delegate_task", { task: "x", runtimeMode: "approval-required", clientRequestId: "down" });
    yield* world.call("create_threads", { threads: [{ prompt: "x", runtimeMode: "full-access" }], clientRequestId: "up2" });
    yield* world.call("t3_thread_send", { threadId: "thread:above", message: "hi", clientRequestId: "send-up" });
    yield* world.call("t3_thread_send", { threadId: "thread:same", message: "hi", clientRequestId: "send-same" });
    yield* world.call("t3_thread_read", { threadId: "thread:above" });
    yield* world.call("t3_thread_interrupt", { threadId: "thread:above" });
    yield* world.call("t3_thread_organize", { threadId: "thread:above", action: "pin" });
    yield* world.call("t3_thread_launch", { title: "Up", runtimeMode: "full-access", scratch: true, clientRequestId: "launch-up" });
    yield* world.call("t3_project_create", { title: "New", workspaceRoot: world.repo });
    yield* world.call("t3_environment_preferences_update", { environmentName: "Mine" });
    yield* world.call("t3_workflow", { action: "start", workflow: "review", idempotencyKey: "a" });
    yield* world.call("schedule_task", { prompt: "x", schedule: { type: "interval", everyMs: 3600000 }, clientRequestId: "sched" });
    yield* world.call("delegate_task", { task: "x", clientRequestId: "idle" }, { as: "thread:idle" });
    yield* world.call("t3_thread_send", { threadId: "thread:same", message: "hi" }, { as: "thread:idle" });
    yield* world.call("t3_thread_list", {}, { as: "thread:idle" });
  }),

  scenario("threads", function* (world) {
    yield* live(world);
    yield* world.seed([
      thread("thread:a", { title: "A" }),
      run("thread:a", 1, { answer: "Done." }),
      thread("thread:busy", { title: "Busy" }),
      run("thread:busy", 1, { status: "running" }),
      thread("thread:native", {
        title: "Native",
        createdBy: "agent",
        creationSource: "provider",
        lineage: { rootThreadId: "thread:caller", parentThreadId: "thread:caller", relationshipToParent: "subagent" },
      }),
    ]);
    yield* world.call("t3_thread_send", { threadId: "thread:a", message: "Next step", clientRequestId: "s1" });
    yield* world.call("t3_thread_send", { threadId: "thread:a", message: "Next step", clientRequestId: "s1" });
    yield* world.call("t3_thread_send", { threadId: "thread:busy", message: "Later", mode: "queue", clientRequestId: "s2" });
    yield* world.call("t3_thread_send", { threadId: "thread:busy", message: "Now", mode: "steer", clientRequestId: "s3" });
    yield* world.call("t3_thread_send", { threadId: "thread:busy", message: "Auto", clientRequestId: "s4" });
    yield* world.call("t3_thread_send", { threadId: "thread:busy", message: "Restart", mode: "restart", clientRequestId: "s5" });
    yield* world.call("t3_thread_send", { threadId: "thread:busy", message: "Fresh", freshContext: true, clientRequestId: "s6" });
    yield* world.call("t3_thread_send", { threadId: "thread:a", message: " ", clientRequestId: "s7" });
    yield* world.call("t3_thread_send", { threadId: "thread:none", message: "x", clientRequestId: "s8" });
    yield* world.call("t3_thread_send", { threadId: "thread:native", message: "x", clientRequestId: "s9" });
    yield* world.call("t3_thread_send", { threadId: "thread:caller", message: "to myself", clientRequestId: "s10" });
    yield* world.call("t3_thread_send", {
      threadId: "thread:busy",
      message: "With output",
      outputSchema: { type: "object", properties: { ok: { type: "boolean" } }, required: ["ok"] },
      clientRequestId: "s11",
    });
    yield* world.call("t3_queue", { action: "list", threadId: "thread:busy" });
    const queued = yield* world.call("t3_queue", { action: "list", threadId: "thread:busy", limit: 1 });
    const queuedId = queued.items?.[0]?.id ?? queued.items?.[0]?.runId ?? queued.runs?.[0]?.id ?? "run:none";
    yield* world.call("t3_queue", { action: "read", threadId: "thread:busy", queuedRunId: queuedId });
    yield* world.call("t3_queue", { action: "edit", threadId: "thread:busy", queuedRunId: queuedId, text: "Later, changed" });
    yield* world.call("t3_queue", { action: "reorder", threadId: "thread:busy", queuedRunId: queuedId, beforeRunId: null });
    yield* world.call("t3_queue", { action: "promote_to_steer", threadId: "thread:busy", queuedRunId: queuedId });
    yield* world.call("t3_queue", { action: "cancel", threadId: "thread:busy", queuedRunId: queuedId });
    yield* world.call("t3_queue", { action: "cancel", threadId: "thread:busy", queuedRunId: "run:none" });
    yield* world.call("t3_queue", { action: "edit", threadId: "thread:busy" });
    yield* world.call("t3_thread_interrupt", { threadId: "thread:busy", reason: "Enough.", clientRequestId: "i1" });
    yield* world.call("t3_thread_interrupt", { threadId: "thread:a", clientRequestId: "i2" });
    yield* world.call("t3_thread_interrupt", { threadId: "thread:busy", stop: true, clientRequestId: "i3" });
    yield* world.call("t3_thread_interrupt", { threadId: "thread:native" });
    yield* world.call("t3_thread_interrupt", { threadId: "thread:none" });
    yield* world.call("t3_thread_update", { action: "rename", title: "New name", clientRequestId: "u1" });
    yield* world.call("t3_thread_update", { action: "rename", clientRequestId: "u2" });
    yield* world.call("t3_thread_update", { action: "regenerate_title", threadId: "thread:a", clientRequestId: "u3" });
    yield* world.call("t3_thread_update", { action: "regenerate_title", title: "x" });
    yield* world.call("t3_thread_update", { action: "rename", title: "x", threadId: "thread:none" });
    yield* world.call("t3_thread_configure", {
      threadId: "thread:a",
      modelSelection: { instanceId: "codex", model: "gpt-5.4-mini" },
    });
    yield* world.call("t3_thread_configure", { threadId: "thread:a" });
    yield* world.call("t3_thread_configure", { modelSelection: { instanceId: "nope", model: "x" } });
    for (const action of ["pin", "unpin", "settle", "unsettle", "mark_unread", "archive", "unarchive", "snooze"])
      yield* world.call("t3_thread_organize", { threadId: "thread:a", action });
    yield* world.call("t3_thread_organize", { threadId: "thread:a", action: "snooze", snoozedUntil: "2026-02-01T00:00:00.000Z" });
    yield* world.call("t3_thread_organize", { threadId: "thread:a", action: "unsnooze" });
    yield* world.call("t3_thread_organize", { threadId: "thread:busy", action: "archive" });
    yield* world.call("t3_thread_organize", { action: "pin" });
    yield* world.call("t3_thread_group", { threadId: "thread:a", action: "group", group: { id: "group:1", name: "Group" } });
    yield* world.call("t3_thread_group", { threadId: "thread:a", action: "ungroup" });
    yield* world.call("t3_thread_transfer", { action: "fork", threadId: "thread:a", title: "Fork" });
    yield* world.call("t3_thread_transfer", { action: "merge_back", threadId: "thread:a" });
    yield* world.call("t3_thread_transfer", { action: "fork", threadId: "thread:none" });
  }, { settings: { threadGroupsEnabled: true } }),

  scenario("requests", function* (world) {
    yield* live(world);
    const pending = (id: string, threadId: string, kind: string) => [
      other("runtime-request.updated", threadId, {
        id,
        nodeId: `node:run:${threadId}:1`,
        providerTurnId: null,
        nativeRequestRef: null,
        kind,
        status: "pending",
        responseCapability: { type: "live", providerSessionId: "provider-session:x" },
        createdAt: at,
        resolvedAt: null,
      }),
    ];
    yield* world.seed([
      thread("thread:asks", { title: "Asks" }),
      run("thread:asks", 1, { status: "waiting" }),
      pending("request:question", "thread:asks", "user_input"),
      item("thread:asks", 150, "run:thread:asks:1", {
        type: "user_input_request",
        status: "waiting",
        requestId: "request:question",
        questions: [
          {
            id: "color",
            header: "Color",
            question: "Which color?",
            options: [
              { label: "Red", description: "Warm" },
              { label: "Blue", description: "Cold" },
            ],
            multiSelect: false,
          },
        ],
      }),
      thread("thread:approves", { title: "Approves" }),
      run("thread:approves", 1, { status: "waiting" }),
      pending("request:approval", "thread:approves", "command"),
    ]);
    yield* world.call("t3_pending_request", { action: "list", threadId: "thread:asks" });
    yield* world.call("t3_pending_request", { action: "list", threadId: "thread:approves" });
    yield* world.call("t3_pending_request", { action: "read", threadId: "thread:asks", requestId: "request:question" });
    yield* world.call("t3_pending_request", { action: "read", threadId: "thread:asks", requestId: "request:none" });
    yield* world.call("t3_pending_request", { action: "read", threadId: "thread:asks" });
    yield* world.call("t3_thread_read", { threadId: "thread:asks" });
    yield* world.call("t3_thread_send", { threadId: "thread:asks", message: "x", mode: "steer", clientRequestId: "blocked" });
    yield* world.call("t3_thread_wait", { threadId: "thread:asks" });
    yield* world.call("t3_pending_request", {
      action: "respond",
      threadId: "thread:approves",
      requestId: "request:approval",
      answers: { a: "b" },
    });
    yield* world.call("t3_pending_request", {
      action: "respond",
      threadId: "thread:asks",
      requestId: "request:question",
      answers: { color: "Red" },
    });
    yield* world.call(
      "request_secret",
      { label: "Key", reason: "To deploy", clientRequestId: "sec", timeoutMs: 1000 },
      { advance: "2 seconds" },
    );
    yield* world.call("request_secret", { label: "Key", reason: "To deploy", value: "abc", clientRequestId: "sec2" });
    yield* world.call("request_secret", { label: " ", reason: "x" });
    yield* world.call("request_secret", { label: "K", reason: "x", url: "not a url" });
  }),

  scenario("schedule", function* (world) {
    yield* live(world);
    yield* world.project("project:other", { workspaceRoot: world.root });
    const made = yield* world.call("schedule_task", {
      prompt: "Check the build",
      schedule: { type: "interval", everyMs: 3600000 },
      title: "Build check",
      clientRequestId: "t1",
    });
    yield* world.call("schedule_task", {
      prompt: "Check the build",
      schedule: { type: "interval", everyMs: 3600000 },
      title: "Build check",
      clientRequestId: "t1",
    });
    yield* world.call("schedule_task", {
      prompt: "Daily",
      schedule: { type: "fixed_time", timeOfDay: "09:30", weekdays: [1, 2] },
      projectId: "project:other",
      bindToCurrentThread: false,
      clientRequestId: "t2",
    });
    yield* world.call("schedule_task", {
      prompt: "Once",
      schedule: { type: "once", runAt: "2026-03-01T10:00:00.000Z" },
      freshSession: true,
      clientRequestId: "t3",
    });
    yield* world.call("schedule_task", { prompt: "Bad", schedule: { type: "interval", everyMs: 5 }, clientRequestId: "t4" });
    yield* world.call("schedule_task", { prompt: "Bad", schedule: { type: "once", runAt: "2020-03-01T10:00:00.000Z" }, clientRequestId: "t5" });
    yield* world.call("schedule_task", { prompt: "No schedule", clientRequestId: "t6" });
    const id = made.scheduledTaskId ?? made.id ?? made.taskId ?? "none";
    yield* world.call("schedule_task", { scheduledTaskId: id, enabled: false });
    yield* world.call("schedule_task", { scheduledTaskId: "none", enabled: false });
    yield* world.call("list_scheduled_tasks", {});
    yield* world.call("list_scheduled_tasks", { projectId: "project:other" });
    yield* world.call("list_scheduled_tasks", { scheduledTaskId: id });
    yield* world.call("run_scheduled_task_now", { taskId: "none" });
    yield* world.call("delete_scheduled_task", { scheduledTaskId: id });
    yield* world.call("delete_scheduled_task", { scheduledTaskId: id });
  }),

  scenario("projects", function* (world) {
    yield* live(world);
    yield* world.call("t3_project_create", { title: "Made", workspaceRoot: `${world.root}/made`, createWorkspaceRootIfMissing: true });
    yield* world.call("t3_project_create", { title: "Missing", workspaceRoot: `${world.root}/missing` });
    yield* world.call("t3_project_create", { title: "Again", workspaceRoot: world.repo });
    const all = yield* world.call("t3_project_list", {});
    const id = all.projects?.find((one: any) => one.title === "Made")?.id ?? "project:none";
    yield* world.call("t3_project_update", { projectId: id, title: "Renamed", pinned: true, autoPull: true });
    yield* world.call("t3_project_update", { projectId: id });
    yield* world.call("t3_project_update", { projectId: "project:none", title: "x" });
    yield* world.call("t3_project_update", { projectId: id, defaultThreadEnvMode: "worktree", projectIcon: { kind: "emoji", emoji: "🐢" } });
    yield* world.call("t3_project_read", { projectId: id });
    yield* world.call("t3_project_delete", { projectId: "project:recorded" });
    yield* world.call("t3_project_delete", { projectId: id });
    yield* world.call("t3_project_delete", { projectId: id });
    yield* world.call("t3_project_clone", { destinationPath: `${world.root}/clone` });
    yield* world.call("t3_environment_preferences_update", {
      environmentName: "Desk",
      defaultThreadEnvMode: "worktree",
      sourceControlWritingStyle: { mode: "conventional_commits" },
    });
    yield* world.call("t3_environment_preferences_update", {});
    yield* world.call("t3_environment_read", {});
    yield* world.call("t3_mcp_server_update", { name: "files", server: { command: "npx", args: ["-y", "files"], env: { ROOT: "${HOME}", TOKEN: "abc" } } });
    yield* world.call("t3_mcp_server_update", { name: "web", server: { url: "https://example.com/mcp", headers: { "X-Team": "a" } } });
    yield* world.call("t3_mcp_server_update", { name: "web", server: { enabled: false } });
    yield* world.call("t3_mcp_server_update", { name: "web", projectId: "project:recorded", server: { enabled: true } });
    yield* world.call("t3_mcp_server_update", { name: "bad name!", server: { command: "x" } });
    yield* world.call("t3_mcp_server_update", { name: "both", server: { command: "x", url: "https://example.com" } });
    yield* world.call("t3_mcp_server_update", { name: "none", server: null });
    yield* world.call("t3_mcp_servers_read", {});
    yield* world.call("t3_mcp_servers_read", { projectId: "project:recorded" });
    yield* world.call("t3_mcp_server_update", { name: "files", server: null });
  }),

  scenario("pulls", function* (world) {
    yield* live(world);
    const url = "https://github.com/octo/repo/pull/";
    yield* world.call("link_pull_request", { url: `${url}7` });
    yield* world.call("link_pull_request", { url: `${url}7` });
    yield* world.call("link_pull_request", { repository: "octo/repo", number: 8 });
    yield* world.call("link_pull_request", { number: 8 });
    yield* world.call("link_pull_request", { url: "https://example.com/nothing" });
    yield* world.call("link_pull_requests", { urls: [`${url}9`, `${url}10/files`, "nonsense"] });
    yield* world.call("link_pull_requests", { urls: [`${url}9`, `${url}10/files`] });
    yield* world.call("list_thread_pull_requests", {});
    yield* world.call("list_thread_pull_requests", { states: ["open"] });
    yield* world.call("watch_pull_request", { url: `${url}7` });
    yield* world.call("watch_pull_request", { url: `${url}99`, until: "checks" });
    yield* world.call("watch_pull_request", {});
    yield* world.call("unwatch_pull_request", { url: `${url}7` });
    yield* world.call("unwatch_pull_request", { url: `${url}98` });
    yield* world.call("unlink_pull_request", { url: `${url}7` });
    yield* world.call("unlink_pull_request", { url: `${url}7` });
    yield* world.call("unlink_pull_requests", { states: ["merged"] });
  }),

  scenario("launch", function* (world) {
    yield* live(world);
    yield* world.call("t3_thread_launch", { title: "Plain", message: "Do it", clientRequestId: "l1" });
    yield* world.call("t3_thread_launch", { title: "Plain", message: "Do it", clientRequestId: "l1" });
    yield* world.call("t3_thread_launch", { title: "Empty", clientRequestId: "l2" });
    yield* world.call("t3_thread_launch", {
      title: "Tree",
      message: "In a worktree",
      workspaceStrategy: { type: "worktree", branch: "work/tree", baseRef: "main" },
      notifyOnCompletion: true,
      clientRequestId: "l3",
    });
    yield* world.call("t3_thread_launch", {
      title: "No base",
      message: "x",
      workspaceStrategy: { type: "worktree", branch: "work/none", baseRef: "nope" },
      clientRequestId: "l4",
    });
    yield* world.call("t3_thread_launch", { title: "x", projectId: "project:none", clientRequestId: "l5" });
    yield* world.call("t3_thread_launch", {
      title: "Claude",
      message: "x",
      modelSelection: { instanceId: "claudeAgent", model: "claude-model-1" },
      runtimeMode: "auto",
      interactionMode: "plan",
      clientRequestId: "l6",
    });
    yield* world.call("t3_thread_launch", {
      title: "Off",
      message: "x",
      modelSelection: { instanceId: "claude_off", model: "x" },
      clientRequestId: "l7",
    });
    yield* world.call("t3_thread_launch", { title: "Notes", notifyOnCompletion: true, clientRequestId: "l8" });
    yield* world.call("delegate_task", { task: "In a worktree", isolation: "worktree", clientRequestId: "w1" });
    yield* world.call("t3_attachment_prepare_upload", {
      upload: { type: "file", name: "notes.txt", mimeType: "text/plain", sizeBytes: 5 },
    });
    yield* world.call("t3_attachment_discard", { attachmentId: "none" });
    yield* world.call("t3_thread_send_attachments", {
      threadId: "thread:caller",
      attachments: [{ type: "file", id: "none", name: "notes.txt", mimeType: "text/plain", sizeBytes: 5 }],
      clientRequestId: "a1",
    });
    yield* world.call("t3_worktree_handoff", { branch: "main" });
    yield* world.call("t3_worktree_handoff", { branch: "handoff/one", baseRef: "main", runSetupScript: false });
    yield* world.call("t3_worktree_status", {});
  }),

  scenario("claude", function* (world) {
    yield* live(world, {
      providerInstanceId: "claudeAgent",
      modelSelection: { instanceId: "claudeAgent", model: "claude-model-0" },
    });
    yield* world.seed([
      thread("thread:sub", {
        title: "Sub",
        lineage: { rootThreadId: "thread:caller", parentThreadId: "thread:caller", relationshipToParent: "subagent" },
      }),
      run("thread:sub", 1, { status: "running" }),
    ]);
    yield* world.caller("thread:sub", "codex", true);
    yield* world.list("thread:caller");
    yield* world.list("thread:sub");
    yield* world.call("t3_background_wait", { taskIds: ["task-1"] });
    yield* world.call("t3_background_wait", { taskIds: [] });
    yield* world.call("t3_background_wait", { taskIds: ["task-1"], waiting: false });
    yield* world.call("orchestrator_capabilities", {});
    yield* world.call("watch_pull_request", { url: "https://github.com/octo/repo/pull/7" }, { as: "thread:sub" });
    yield* world.call("t3_workflow", { action: "list" });
    yield* world.call("t3_workflow", { action: "start", workflow: "review", idempotencyKey: "k" });
  }, { settings: { workflowsEnabled: true, threadGroupsEnabled: true } }),
];
