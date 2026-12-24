// Every state a lost process can leave, as the events that write it. Each is recovered in several
// ways: after a crash, after a planned stop, and by a server that is stopped twice.

export const START = Date.UTC(2026, 0, 5, 10, 0, 0);
const at = (seconds: number) => new Date(START + seconds * 1000).toISOString();
const T = at(0);
const RAN = at(-60);

type Json = Record<string, any>;
const driver = "codex";
const codex = { instanceId: "codex", model: "gpt-5.4" };
const ref = (nativeId: string, strength = "strong", of = driver) => ({ driver: of, nativeId, strength });
const capabilities = await (async () => {
  const support = await import("server/orchestration-v2/Adapters/CodexAdapterSupport.ts");
  return (support as any).CodexProviderCapabilities;
})();

class World {
  events: Json[] = [];
  effects: Json[] = [];
  put(type: string, threadId: string, payload: Json, more: Json = {}) {
    this.events.push({ id: `setup:${this.events.length}`, type, threadId, occurredAt: RAN, payload, ...more });
    return payload;
  }
  thread(id: string, more: Json = {}) {
    this.put("thread.created", id, {
      createdBy: "user",
      creationSource: "web",
      id,
      projectId: "project",
      title: id,
      providerInstanceId: "codex",
      modelSelection: codex,
      runtimeMode: "full-access",
      interactionMode: "default",
      branch: null,
      worktreePath: "/work/tree",
      activeProviderThreadId: null,
      lineage: { parentThreadId: null, relationshipToParent: null, rootThreadId: id },
      forkedFrom: null,
      createdAt: RAN,
      updatedAt: RAN,
      archivedAt: null,
      settledOverride: null,
      settledAt: null,
      lastVisitedAt: null,
      deletedAt: null,
      ...more,
    });
    return new Thread(this, id);
  }
  effect(id: string, threadId: string, request: Json, more: Json = {}) {
    this.effects.push({
      id,
      commandId: `command:${id}`,
      threadId,
      request,
      status: "pending",
      attemptCount: 0,
      createdAt: RAN,
      ...more,
    });
  }
}

class Thread {
  item = 0;
  constructor(
    readonly world: World,
    readonly id: string,
  ) {}
  put(type: string, payload: Json, more: Json = {}) {
    return this.world.put(type, this.id, payload, more);
  }
  session(more: Json = {}, id = `session:${this.id}`) {
    return this.put("provider-session.attached", {
      id,
      driver,
      providerInstanceId: "codex",
      status: "ready",
      cwd: "/work/tree",
      model: codex.model,
      capabilities,
      createdAt: RAN,
      updatedAt: RAN,
      lastError: null,
      ...more,
    });
  }
  native(more: Json = {}, id = `pt:${this.id}`) {
    return this.put("provider-thread.updated", {
      id,
      appThreadId: this.id,
      ownerNodeId: null,
      driver,
      providerInstanceId: "codex",
      providerSessionId: `session:${this.id}`,
      nativeThreadRef: ref(`native:${id}`),
      nativeConversationHeadRef: null,
      status: "active",
      firstRunOrdinal: 1,
      lastRunOrdinal: 1,
      handoffIds: [],
      forkedFrom: null,
      createdAt: RAN,
      updatedAt: RAN,
      ...more,
    });
  }
  run(ordinal: number, status: string, more: Json = {}) {
    const id = `run:${this.id}:${ordinal}`;
    const begun = !["preparing", "starting", "queued"].includes(status);
    const ended = ["completed", "failed", "cancelled", "interrupted"].includes(status);
    return this.put(
      "run.created",
      {
        id,
        threadId: this.id,
        ordinal,
        providerInstanceId: "codex",
        modelSelection: codex,
        providerThreadId: `pt:${this.id}`,
        userMessageId: `message:${id}`,
        rootNodeId: `node:${id}`,
        activeAttemptId: status === "queued" ? null : `attempt:${id}`,
        status,
        requestedAt: at(-120 + ordinal),
        startedAt: begun ? RAN : null,
        completedAt: ended ? T : null,
        checkpointId: null,
        contextHandoffId: null,
        ...(status === "queued" ? { queuePosition: ordinal } : {}),
        ...more,
      },
      { runId: id },
    );
  }
  attempt(run: Json, status: string, more: Json = {}) {
    return this.put(
      "run-attempt.created",
      {
        id: `attempt:${run.id}`,
        runId: run.id,
        attemptOrdinal: 1,
        rootNodeId: `node:${run.id}`,
        providerInstanceId: "codex",
        providerThreadId: `pt:${this.id}`,
        providerTurnId: null,
        reason: "initial",
        status,
        startedAt: status === "pending" ? null : RAN,
        completedAt: null,
        ...more,
      },
      { runId: run.id },
    );
  }
  node(id: string, more: Json = {}) {
    return this.put("node.updated", {
      id,
      threadId: this.id,
      runId: null,
      parentNodeId: null,
      rootNodeId: id,
      kind: "root_turn",
      status: "running",
      countsForRun: true,
      providerThreadId: `pt:${this.id}`,
      providerTurnId: null,
      nativeItemRef: null,
      runtimeRequestId: null,
      checkpointScopeId: null,
      startedAt: more.status === "pending" ? null : RAN,
      completedAt: null,
      ...more,
    });
  }
  turn(run: Json | null, status: string, more: Json = {}) {
    return this.put("provider-turn.updated", {
      id: `turn:${run?.id ?? this.id}`,
      providerThreadId: `pt:${this.id}`,
      nodeId: run ? `node:${run.id}` : `root:${this.id}`,
      runAttemptId: run ? `attempt:${run.id}` : null,
      nativeTurnRef: ref(`native-turn:${run?.id ?? this.id}`),
      ordinal: run?.ordinal ?? 1,
      status,
      startedAt: RAN,
      completedAt: status === "running" ? null : T,
      ...more,
    });
  }
  message(run: Json, more: Json = {}) {
    return this.put("message.updated", {
      id: run.userMessageId,
      threadId: this.id,
      runId: run.id,
      nodeId: null,
      role: "user",
      text: "Do the work",
      attachments: [],
      streaming: false,
      createdAt: RAN,
      updatedAt: RAN,
      createdBy: "user",
      creationSource: "web",
      ...more,
    });
  }
  row(type: string, run: Json | null, more: Json = {}) {
    this.item += 1;
    const status = more.status ?? "running";
    return this.put("turn-item.updated", {
      id: `item:${this.id}:${this.item}`,
      type,
      threadId: this.id,
      runId: run?.id ?? null,
      nodeId: run?.rootNodeId ?? null,
      providerThreadId: `pt:${this.id}`,
      providerTurnId: null,
      nativeItemRef: null,
      parentItemId: null,
      ordinal: this.item,
      status,
      title: null,
      startedAt: RAN,
      completedAt: ["running", "pending", "waiting"].includes(status) ? null : T,
      updatedAt: RAN,
      ...more,
    });
  }
  prompt(run: Json, more: Json = {}, message: Json = {}) {
    this.message(run, message);
    return this.row("user_message", run, {
      messageId: run.userMessageId,
      inputIntent: run.status === "queued" ? "queued_turn" : "turn_start",
      text: "Do the work",
      attachments: [],
      createdBy: message.createdBy ?? "user",
      creationSource: message.creationSource ?? "web",
      status: run.status === "queued" ? "pending" : "completed",
      ...more,
    });
  }
  /** A turn before its start reached the provider. */
  starting(message: Json = {}, more: Json = {}, ordinal = 1) {
    const run = this.run(ordinal, "starting", more);
    this.attempt(run, "pending");
    this.node(run.rootNodeId, { runId: run.id, status: "pending" });
    this.prompt(run, {}, message);
    this.world.effect(`start:${run.id}`, this.id, { type: "provider-turn.start", runId: run.id });
    return run;
  }
  /** A turn the provider works on, with an answer half written. */
  running(more: Json = {}, message: Json = {}, ordinal = 1) {
    const run = this.run(ordinal, "running", more);
    this.attempt(run, "running", { providerTurnId: `turn:${run.id}` });
    this.node(run.rootNodeId, { runId: run.id });
    this.prompt(run, {}, message);
    this.turn(run, "running");
    return run;
  }
  answering(run: Json) {
    this.put("message.updated", {
      id: `answer:${run.id}`,
      threadId: this.id,
      runId: run.id,
      nodeId: null,
      role: "assistant",
      text: "Half an ans",
      attachments: [],
      streaming: true,
      createdAt: RAN,
      updatedAt: RAN,
      createdBy: "agent",
      creationSource: "provider",
    });
    this.row("assistant_message", run, { messageId: `answer:${run.id}`, text: "Half an ans", streaming: true });
  }
  completed(more: Json = {}, ordinal = 1) {
    const run = this.run(ordinal, "completed", more);
    this.attempt(run, "completed", { completedAt: T });
    this.node(run.rootNodeId, { runId: run.id, status: "completed", completedAt: T });
    this.prompt(run);
    this.turn(run, "completed");
    return run;
  }
  request(run: Json, kind: string, capability: Json, card: Json | null, more: Json = {}) {
    const id = `request:${this.id}:${this.item}`;
    const nodeId = `node:${id}`;
    const asks = kind === "user_input";
    this.node(nodeId, {
      runId: run.id,
      parentNodeId: run.rootNodeId,
      rootNodeId: run.rootNodeId,
      kind: asks ? "user_input_request" : "approval_request",
      status: "waiting",
      runtimeRequestId: id,
      ...more,
    });
    this.put("runtime-request.updated", {
      id,
      nodeId,
      providerTurnId: `turn:${run.id}`,
      nativeRequestRef: ref(`native:${id}`),
      kind,
      status: "pending",
      responseCapability: capability,
      createdAt: RAN,
      resolvedAt: null,
    });
    if (card)
      this.row(asks ? "user_input_request" : "approval_request", run, {
        requestId: id,
        nodeId,
        status: "waiting",
        ...(asks
          ? { questions: [{ id: "q", header: "Pick", question: "Which one?", options: [] }] }
          : { requestKind: kind }),
        ...card,
      });
    return id;
  }
  subagent(run: Json | null, origin: string, more: Json = {}, item: Json | null = {}) {
    const id = `task:${this.id}:${this.item}`;
    const shared = {
      threadId: this.id,
      runId: run?.id ?? null,
      origin,
      driver,
      providerInstanceId: "codex",
      childThreadId: null,
      prompt: "Look at it",
      status: "running",
      result: null,
      startedAt: RAN,
      completedAt: null,
      updatedAt: RAN,
    };
    this.node(id, {
      runId: run?.id ?? null,
      parentNodeId: run?.rootNodeId ?? null,
      rootNodeId: run?.rootNodeId ?? id,
      kind: "subagent",
    });
    this.put("subagent.updated", {
      ...shared,
      id,
      parentNodeId: run?.rootNodeId ?? "node:none",
      createdBy: "agent",
      providerThreadId: `pt:${this.id}`,
      nativeTaskRef: ref(`native:${id}`),
      title: "helper",
      model: null,
      ...more,
    });
    if (item)
      this.row("subagent", run, {
        nodeId: id,
        subagentId: id,
        origin,
        driver,
        providerInstanceId: "codex",
        childThreadId: more.childThreadId ?? null,
        prompt: "Look at it",
        result: null,
        title: "helper",
        nativeItemRef: ref(`native:${id}`),
        ...item,
      });
    return id;
  }
}

const live = (thread: string) => ({ type: "live", providerSessionId: `session:${thread}` });

const states: Record<string, (world: World) => void | Json> = {};
/** One thread with a session and a provider thread. */
const one = (name: string, build: (thread: Thread, world: World) => void | Json, more: Json = {}) => {
  states[name] = (world) => {
    const thread = world.thread("t", more);
    thread.session();
    thread.native();
    return build(thread, world);
  };
};
const off = { settings: { continueThreadsAfterServerUpdate: false } };
const agent = { createdBy: "agent", creationSource: "mcp" };

// ---- a turn that had not reached the provider
one("starting: the user's first prompt", (t) => void t.starting());
one("starting: the user's prompt with the setting off", (t) => (t.starting(), off));
one("starting: the setting off for this project only", (t) => {
  t.starting();
  return { settings: { projectSettingsOverrides: { project: { continueThreadsAfterServerUpdate: false } } } };
});
one("starting: a later prompt of the user", (t) => {
  t.completed();
  t.starting({}, {}, 2);
});
one("starting: the user's prompt with others queued behind it", (t) => {
  t.starting();
  for (const ordinal of [2, 3]) t.prompt(t.run(ordinal, "queued"));
});
one("starting: a delegated prompt", (t) => void t.starting(agent));
one("starting: a delegated prompt with the setting off", (t) => (t.starting(agent), off));
one("starting: a scheduled prompt", (t) => void t.starting({ scheduledTaskId: "schedule" }));
one("starting: a notification", (t) => {
  t.starting({
    createdBy: "agent",
    creationSource: "server",
    notification: { source: { kind: "command" }, outcome: "completed", summary: "The build ended" },
  });
});
one("starting: a delegated result for the parent", (t) => {
  t.starting({ createdBy: "agent", creationSource: "server", delegatedCompletion: { parentRunId: "run:t:1", generation: 1, taskIds: [] } });
});
one("starting: stop was asked for", (t) => {
  const run = t.starting(agent);
  t.row("run_interrupt_request", run, { status: "completed", message: "Stop" });
});
one("starting: an archived thread", (t) => void t.starting(agent), { archivedAt: RAN });
one("starting: a snoozed thread", (t) => void t.starting(agent), { snoozedUntil: at(3600), snoozedAt: RAN });
one("starting: a restarted attempt", (t) => {
  const run = t.run(1, "starting", { startedAt: RAN });
  t.attempt(run, "pending");
  t.node(run.rootNodeId, { runId: run.id });
  t.prompt(run);
  t.turn(run, "cancelled");
});
one("starting: a provider turn exists", (t) => {
  const run = t.starting();
  t.turn(run, "running");
});
one("starting: a continuation of an earlier restart", (t) => {
  const cut = t.run(1, "cancelled");
  t.attempt(cut, "cancelled", { completedAt: T });
  t.prompt(cut);
  t.turn(cut, "cancelled");
  t.starting(
    { createdBy: "agent", creationSource: "server", notification: { source: { kind: "system" }, outcome: "updated", summary: "Restarted" } },
    { restartContinuationOfRunId: cut.id },
    2,
  );
});
one("starting: an unsent continue after a usage limit", (t) => {
  const failed = t.run(1, "failed");
  t.attempt(failed, "failed", { completedAt: T });
  t.prompt(failed);
  t.turn(failed, "failed");
  t.starting({ createdBy: "agent", creationSource: "server" }, { usageLimitContinuationOfRunId: failed.id }, 2);
}, { limitRecovery: { requestId: "command:old", runId: "run:t:1", resetAt: at(-30), autoResume: true } });
one("starting: an unsent continue the user took over", (t) => {
  t.starting({ createdBy: "agent", creationSource: "server" }, { usageLimitContinuationOfRunId: "run:t:0" });
});
one("preparing: a worktree that was never made", (t) => {
  const run = t.run(1, "preparing", { workspacePreparation: { type: "worktree", baseRef: "main" }, activeAttemptId: null });
  t.node(run.rootNodeId, { runId: run.id, status: "pending" });
  t.prompt(run);
  t.row("command_execution", run, { input: "git worktree add", title: "Preparing workspace" });
}, { worktreePath: null });
one("preparing: a worktree that exists", (t) => {
  const run = t.run(1, "preparing", { workspacePreparation: { type: "worktree", baseRef: "main" }, activeAttemptId: null });
  t.prompt(run);
});
one("running: the provider never accepted the prompt", (t, world) => {
  const run = t.run(1, "running");
  t.attempt(run, "running");
  t.node(run.rootNodeId, { runId: run.id });
  t.prompt(run);
  world.effect("start", "t", { type: "provider-turn.start", runId: run.id }, { status: "running", attemptCount: 1 });
});
one("running: a delegated prompt the provider never accepted", (t) => {
  const run = t.run(1, "running");
  t.attempt(run, "running");
  t.node(run.rootNodeId, { runId: run.id });
  t.prompt(run, {}, agent);
});

// ---- a turn at work
one("running: a turn at work", (t) => {
  const run = t.running();
  t.answering(run);
  t.row("reasoning", run, { text: "Hm", streaming: true });
  t.row("proposed_plan", run, { planId: "plan", markdown: "# Plan", streaming: true });
  t.row("command_execution", run, { input: "make", nativeItemRef: ref("call") });
  t.row("file_change", run, { fileName: "a.ts", status: "completed" });
  t.row("todo_list", run, { planId: "todo", steps: [] });
});
one("running: a turn at work with the setting off", (t) => (t.running(), off));
one("running: on for this project only", (t) => {
  t.running();
  return { settings: { continueThreadsAfterServerUpdate: false, projectSettingsOverrides: { project: { continueThreadsAfterServerUpdate: true } } } };
});
one("running: queued prompts wait behind it", (t) => {
  t.running();
  t.prompt(t.run(2, "queued"));
  t.prompt(t.run(3, "queued", { queueHeld: true }));
});
one("running: stop was asked for", (t) => {
  const run = t.running();
  t.row("run_interrupt_request", run, { status: "completed", message: "Stop" });
});
one("running: a steer nobody read", (t) => {
  const run = t.running();
  t.message({ id: run.id, userMessageId: "steer" });
  t.row("user_message", run, { messageId: "steer", inputIntent: "steer", text: "Also this", attachments: [], createdBy: "user", creationSource: "web", status: "pending" });
  t.row("notification", run, { source: { kind: "system", launchedThreadId: "other" }, outcome: "completed", summary: "A thread ended", status: "pending" });
  t.row("notification", run, { source: { kind: "command" }, outcome: "completed", summary: "A command ended", status: "pending" });
});
one("running: cards that wait for the user", (t) => {
  const run = t.running();
  t.row("secret_request", run, { status: "waiting", secretStatus: "pending", label: "Token", reason: "For the deploy" });
});
one("running: cards that a message answers", (t) => {
  const run = t.running();
  t.row("link_request", run, { status: "waiting", linkStatus: "pending", reason: "To deploy" });
  t.row("handoff_request", run, { status: "waiting", handoffStatus: "pending" });
});
for (const [name, native] of [
  ["a weak native id", { nativeThreadRef: ref("n", "weak") }],
  ["no native thread", { nativeThreadRef: null }],
  ["an idle provider thread", { status: "idle" }],
  ["a closed provider thread", { status: "closed" }],
  ["another provider's thread", { providerInstanceId: "codex-2" }],
  ["a provider thread of a subagent", { ownerNodeId: "node:x" }],
] as const)
  states[`running: ${name}`] = (world) => {
    const t = world.thread("t");
    t.session();
    t.native(native);
    t.running();
  };
states["running: a stopped session"] = (world) => {
  const t = world.thread("t");
  t.session({ status: "stopped" });
  t.native();
  t.running();
};
states["running: a failed session"] = (world) => {
  const t = world.thread("t");
  t.session({ status: "error", lastError: "It broke" });
  t.native();
  t.running();
};
one("running: the thread moved to another provider", (t) => void t.running(), {
  providerInstanceId: "codex-2",
  modelSelection: { instanceId: "codex-2", model: "gpt-5.4" },
});
one("running: a maintenance command", (t) => void t.running({}, { text: "/compact" }));
one("running: an archived thread", (t) => void t.running(), { archivedAt: RAN });
one("running: a deleted thread", (t) => void t.running(), { deletedAt: RAN });
one("running: a snoozed thread", (t) => void t.running(), { snoozedUntil: at(3600), snoozedAt: RAN });
one("running: a settled thread", (t) => void t.running(), { settledOverride: "settled", settledAt: RAN });
one("running: a turn that failed already", (t) => {
  const run = t.running();
  t.row("error", run, { status: "failed", failure: { class: "usage_limit", message: "Limit", code: null, retryable: null, resetAt: at(3600) } });
});
one("running: the provider turn has ended", (t) => {
  const run = t.run(1, "running");
  t.attempt(run, "running", { providerTurnId: `turn:${run.id}` });
  t.node(run.rootNodeId, { runId: run.id });
  t.prompt(run);
  t.turn(run, "completed");
});
one("running: the third continuation in a row", (t, world) => {
  for (const ordinal of [1, 2, 3]) {
    const cut = t.run(ordinal, "cancelled", ordinal > 1 ? { restartContinuationOfRunId: `run:t:${ordinal - 1}` } : {});
    t.attempt(cut, "cancelled", { completedAt: T });
    t.prompt(cut);
    t.turn(cut, "cancelled");
  }
  t.running({ restartContinuationOfRunId: "run:t:3" }, agent, 4);
  world.effect("effect:restart-continuation:run:t:3", "t", { type: "provider-runtime.continue", sourceRunId: "run:t:3", processLossCount: 3 }, { status: "succeeded", attemptCount: 1 });
});
one("running: a continuation after a planned restart", (t, world) => {
  const cut = t.run(1, "cancelled");
  t.attempt(cut, "cancelled", { completedAt: T });
  t.prompt(cut);
  t.turn(cut, "cancelled");
  t.running({ restartContinuationOfRunId: cut.id }, agent, 2);
  world.effect("effect:restart-continuation:run:t:1", "t", { type: "provider-runtime.continue", sourceRunId: "run:t:1", processLossCount: 0 }, { status: "succeeded", attemptCount: 1 });
});
one("running: two runs of one thread", (t) => {
  t.running();
  t.running({}, {}, 2);
});

// ---- questions and approvals
one("request: an approval", (t) => {
  const run = t.running();
  t.request(run, "command", live("t"), {});
});
one("request: a question", (t) => {
  const run = t.running();
  t.request(run, "user_input", live("t"), {});
});
one("request: a question without a card", (t) => {
  const run = t.running();
  t.request(run, "user_input", live("t"), null);
});
one("request: a question with nothing to ask", (t) => {
  const run = t.running();
  t.request(run, "user_input", live("t"), { questions: [] });
});
one("request: a question that is answered by message", (t) => {
  const run = t.completed();
  t.request(run, "user_input", { type: "message" }, { responseMode: "message" });
});
one("request: an approval after its run ended", (t) => {
  const run = t.completed();
  t.request(run, "command", live("t"), {});
});
one("request: a question of an unstarted run", (t) => {
  const run = t.starting(agent);
  t.request(run, "user_input", live("t"), {});
});
states["request: a question of a native subagent's thread"] = (world) => {
  const parent = world.thread("p");
  parent.session();
  parent.native({ status: "idle" });
  const t = world.thread("t", {
    createdBy: "agent",
    creationSource: "provider",
    lineage: { parentThreadId: "p", relationshipToParent: "subagent", rootThreadId: "p" },
    forkedFrom: { type: "node", threadId: "p", nodeId: "node:p" },
  });
  t.session();
  t.native();
  const run = t.running();
  t.request(run, "user_input", live("t"), {});
};

// ---- work that outlives its turn
one("background: a command after its turn", (t) => {
  const run = t.completed();
  t.row("command_execution", run, { input: "npm run dev", nativeItemRef: ref("dev"), title: "dev server" });
});
one("background: a command the agent waits for", (t) => {
  const run = t.completed();
  t.row("command_execution", run, { input: "make test", nativeItemRef: ref("test"), completionWake: "always" });
});
one("background: a waiting run", (t) => {
  const run = t.run(1, "waiting");
  t.attempt(run, "completed", { completedAt: T });
  t.node(run.rootNodeId, { runId: run.id, status: "waiting" });
  t.prompt(run);
  t.turn(run, "completed");
  t.row("command_execution", run, { input: "make test", nativeItemRef: ref("test"), completionWake: "always" });
});
one("background: a native subagent after its turn", (t) => void t.subagent(t.completed(), "provider_native"));
one("background: a native subagent in its turn", (t) => void t.subagent(t.running(), "provider_native"));
one("background: a parked native subagent", (t) => void t.subagent(t.completed(), "provider_native", { status: "idle", parked: true }, { status: "idle" }));
one("background: a native subagent without a row", (t) => void t.subagent(t.completed(), "provider_native", {}, null));
states["background: tasks only the provider thread lists"] = (world) => {
  const t = world.thread("t");
  t.session();
  t.native({
    status: "idle",
    pendingBackgroundTasks: [
      { taskId: "a", description: "The build", kind: "command", awaited: true },
      { taskId: "b", description: "A watcher", kind: "monitor" },
      { taskId: "c", kind: "subagent", description: "A helper" },
      { taskId: "d", kind: "command", description: "Its command", parentTaskId: "c" },
    ],
  });
  t.completed();
};
states["background: a listed task that has a row"] = (world) => {
  const t = world.thread("t");
  t.session();
  t.native({ status: "idle", pendingBackgroundTasks: [{ taskId: "a", nativeItemId: "call", description: "The build", kind: "command", awaited: true }] });
  t.row("command_execution", t.completed(), { input: "make", nativeItemRef: ref("call") });
};
states["background: awaited work of a session that had stopped"] = (world) => {
  const t = world.thread("t");
  t.session({ status: "stopped" });
  t.native({ status: "idle", pendingBackgroundTasks: [{ taskId: "a", description: "The build", kind: "command", awaited: true }] });
  t.completed();
};
states["background: a native subagent with its own provider thread"] = (world) => {
  const t = world.thread("t");
  t.session();
  t.native({ status: "idle" });
  t.native({ status: "active", appThreadId: "child", firstRunOrdinal: null, lastRunOrdinal: null }, "pt:child");
  t.subagent(t.completed(), "provider_native", { providerThreadId: "pt:child" }, { providerThreadId: "pt:child" });
};
states["background: the turn of a native child thread"] = (world) => {
  const parent = world.thread("p");
  parent.session();
  parent.native({ status: "idle" });
  const t = world.thread("t", {
    createdBy: "agent",
    creationSource: "provider",
    lineage: { parentThreadId: "p", relationshipToParent: "subagent", rootThreadId: "p" },
  });
  t.native({ providerSessionId: "session:p", firstRunOrdinal: null, lastRunOrdinal: null });
  t.node("root:t", { providerTurnId: "turn:t", countsForRun: false });
  t.turn(null, "running");
  t.row("command_execution", null, { input: "sleep 300", nodeId: "root:t" });
  parent.subagent(null, "provider_native", { childThreadId: "t", providerThreadId: "pt:t" });
};
one("background: work of a turn with a later one", (t) => {
  const first = t.completed();
  t.row("command_execution", first, { input: "npm run dev", nativeItemRef: ref("dev") });
  t.running({}, {}, 2);
});

// ---- delegated tasks
const delegation = (parentStatus: "running" | "completed", wake: string) => (world: World) => {
  const parent = world.thread("p");
  parent.session();
  parent.native({ status: parentStatus === "running" ? "active" : "idle" });
  const run = parentStatus === "running" ? parent.running() : parent.completed();
  const task = parent.subagent(run, "app_owned", { childThreadId: "c", completionWake: wake, nativeTaskRef: null });
  const child = world.thread("c", {
    createdBy: "agent",
    creationSource: "mcp",
    lineage: { parentThreadId: "p", relationshipToParent: "subagent", rootThreadId: "p" },
    forkedFrom: { type: "node", threadId: "p", nodeId: task },
  });
  child.session();
  child.native();
  return child;
};
states["delegated: parent and child at work"] = (world) => void delegation("running", "settled_only")(world).running({}, agent);
states["delegated: the parent ended, the child works"] = (world) => void delegation("completed", "always")(world).running({}, agent);
states["delegated: the child's prompt was not sent"] = (world) => void delegation("running", "always")(world).starting(agent);
states["delegated: the parent was asked to stop"] = (world) => {
  const child = delegation("running", "always")(world);
  world.put("turn-item.updated", "p", {
    id: "stop", type: "run_interrupt_request", threadId: "p", runId: "run:p:1", nodeId: "node:run:p:1", providerThreadId: "pt:p",
    providerTurnId: null, nativeItemRef: null, parentItemId: null, ordinal: 9, status: "completed", title: null,
    startedAt: RAN, completedAt: RAN, updatedAt: RAN, message: "Stop",
  });
  child.running({}, agent);
};
one("delegated: a task on another machine", (t) => {
  t.subagent(t.running(), "app_owned", { remoteChild: { environmentId: "env", threadId: "far", label: "Server" }, completionWake: "settled_only", nativeTaskRef: null }, { remoteChild: { environmentId: "env", threadId: "far", label: "Server" } });
});

// ---- queued runs
one("queued: the user's prompts", (t) => {
  t.completed();
  t.prompt(t.run(2, "queued", { queuePosition: 2 }));
  t.prompt(t.run(3, "queued", { queuePosition: 1 }));
});
one("queued: already held", (t) => void t.prompt(t.run(1, "queued", { queueHeld: true })));
one("queued: news the lost process would have delivered", (t) => {
  t.prompt(t.run(1, "queued"), {}, {
    createdBy: "agent",
    creationSource: "provider",
    notification: { source: { kind: "background_task" }, outcome: "updated", summary: "Background activity" },
  });
  t.prompt(t.run(2, "queued"));
});

// ---- effects
one("effects: a checkpoint that ends its run", (t, world) => {
  const run = t.run(1, "waiting");
  t.attempt(run, "completed", { completedAt: T });
  t.node(run.rootNodeId, { runId: run.id, status: "waiting" });
  t.prompt(run);
  t.turn(run, "completed");
  world.effect("checkpoint", "t", { type: "checkpoint.capture", runId: run.id, scopeId: "scope" }, {
    commandId: `command:effect:checkpoint.capture:${run.id}`, status: "running", attemptCount: 1,
  });
});
one("effects: of every kind, in every state", (t, world) => {
  t.completed();
  const requests: Json[] = [
    { type: "provider-turn.start", runId: "run:t:1" },
    { type: "provider-turn.interrupt", providerSessionId: "session:t", providerThreadId: "pt:t", providerTurnId: "turn:run:t:1" },
    { type: "terminal.cleanup" },
    { type: "provider-session.detach", providerSessionId: "session:t" },
    { type: "thread-title.generate", kind: { type: "regenerate" } },
    { type: "delegated-tasks.stop" },
  ];
  for (const [index, request] of requests.entries())
    for (const status of ["pending", "running", "succeeded", "failed", "cancelled"])
      world.effect(`${index}:${status}`, "t", request, { status, attemptCount: status === "pending" ? 0 : 1 });
});
states["effects: of a thread with nothing else open"] = (world) => {
  const t = world.thread("t");
  world.effect("start", "t", { type: "provider-turn.start", runId: "run:gone" }, { status: "running", attemptCount: 2 });
  world.effect("clean", "t", { type: "terminal.cleanup" }, { status: "running", attemptCount: 2 });
};

// ---- sessions
states["sessions: one shared by three threads"] = (world) => {
  for (const id of ["a", "b", "c"]) {
    const t = world.thread(id);
    t.session({}, "shared");
    t.native({ providerSessionId: "shared", status: id === "c" ? "active" : "idle" });
    if (id === "a") t.completed();
    if (id === "b") t.row("command_execution", t.completed(), { input: "make", nativeItemRef: ref("x"), completionWake: "always" });
    if (id === "c") t.running();
  }
};
states["sessions: detached while its provider thread is active"] = (world) => {
  const t = world.thread("t", { settledAt: RAN });
  t.completed();
  t.session();
  t.put("provider-session.detached", { providerSessionId: "session:t", detachedAt: RAN, reason: "Thread settled." });
  t.native({ providerSessionId: null });
};
one("sessions: idle and open", (t) => {
  t.completed();
});
states["nothing: a finished thread"] = (world) => {
  const t = world.thread("t");
  t.session({ status: "stopped" });
  t.native({ status: "idle" });
  t.completed();
};
states["ten agents at work"] = (world) => {
  for (let index = 0; index < 10; index++) {
    const t = world.thread(`t${index}`);
    t.session();
    t.native();
    t.answering(t.running());
  }
};

const step = (name: string, wait = 1000) => ({ do: name, wait });
const ways: Record<string, Json[]> = {
  crash: [step("startup"), step("continue"), step("startup")],
  "planned restart": [step("prepare"), step("shutdown"), step("startup"), step("continue"), step("startup")],
  "planned restart after a day": [step("prepare"), step("shutdown"), step("startup", 86_400_000)],
  "crash while stopping": [step("prepare"), step("startup"), step("continue")],
  "cut four times before the prompt was sent": Array.from({ length: 4 }, () => [step("prepare"), step("shutdown"), step("startup"), step("claim")]).flat(),
};

export const cases = Object.entries(states).flatMap(([name, build]) =>
  Object.entries(ways).map(([way, steps]) => {
    const world = new World();
    const more = (build(world) ?? {}) as Json;
    return { name: `${name} / ${way}`, settings: more.settings ?? {}, events: world.events, effects: world.effects, steps };
  }),
);
