// Invented chats in the form the server sends them, for tests and pictures.

type Json = Record<string, unknown>;

/** One thing the agent did. */
export type Step =
  | { say: string; streaming?: boolean }
  | { think: string; streaming?: boolean }
  | { run: string; output?: string; exitCode?: number; title?: string; running?: boolean }
  | { edit: string; diff?: string; added?: number; removed?: number }
  | { find: string; hits?: [file: string, line: number, preview: string][] }
  | { web: string; hits?: [title: string, url: string][] }
  | { todo: [text: string, status: "pending" | "running" | "completed"][] }
  | { tool: string; input: unknown; output?: unknown; failed?: boolean }
  | { item: Json };

/** A message of the user and what followed. */
export interface Turn {
  user: string;
  steps: Step[];
  /** The turn's own fields: `attachments`, `senderThreadId`, … */
  message?: Json;
  status?: "completed" | "running" | "failed" | "interrupted";
  /** How long it took. */
  seconds?: number;
}

const THREAD = "sample-thread";
const SESSION = "sample-provider-thread";
const START = Date.parse("2026-12-23T09:00:00Z");
const iso = (at: number) => new Date(at).toISOString();

function stepItem(step: Step): Json {
  if ("say" in step) {
    return { type: "assistant_message", text: step.say, attachments: [], streaming: step.streaming ?? false };
  }
  if ("think" in step) return { type: "reasoning", text: step.think, streaming: step.streaming ?? false };
  if ("run" in step) {
    return {
      type: "command_execution",
      title: step.title ?? null,
      input: step.run,
      ...(step.output !== undefined && { output: step.output }),
      ...(step.exitCode !== undefined && { exitCode: step.exitCode }),
      ...(step.running && { status: "running", completedAt: null }),
      ...(step.exitCode ? { status: "failed" } : {}),
    };
  }
  if ("edit" in step) {
    return {
      type: "file_change",
      fileName: step.edit,
      ...(step.diff !== undefined && { diffStr: step.diff }),
      additions: step.added ?? 0,
      deletions: step.removed ?? 0,
    };
  }
  if ("find" in step) {
    const results = (step.hits ?? []).map(([fileName, line, preview]) => ({ fileName, line, preview }));
    return { type: "file_search", pattern: step.find, results };
  }
  if ("web" in step) {
    return { type: "web_search", patterns: [step.web], results: (step.hits ?? []).map(([title, url]) => ({ title, url })) };
  }
  if ("todo" in step) {
    const steps = step.todo.map(([text, status], at) => ({ id: `step-${at}`, text, status }));
    return { type: "todo_list", planId: "sample-plan", steps };
  }
  if ("tool" in step) {
    return {
      type: "dynamic_tool",
      toolName: step.tool,
      input: step.input,
      ...(step.output !== undefined && { output: step.output }),
      ...(step.failed && { status: "failed" }),
    };
  }
  return step.item;
}

/** The chat as the server's snapshot of it. */
export function chatOf(turns: readonly Turn[]): string {
  const runs: Json[] = [];
  const attempts: Json[] = [];
  const nodes: Json[] = [];
  const items: Json[] = [];
  const providerTurns: Json[] = [];
  const checkpoints: Json[] = [];
  let at = START;
  // Where a rewind can go back to.
  const checkpoint = (ordinal: number, runId: string | null) =>
    checkpoints.push({
      id: `checkpoint-${ordinal}`,
      threadId: THREAD,
      scopeId: "sample-scope",
      runId,
      nodeId: `node-${ordinal}`,
      parentCheckpointId: null,
      ordinalWithinScope: ordinal,
      appRunOrdinal: ordinal || null,
      ref: `refs/vanish/sample/${ordinal}`,
      status: "ready",
      files: [],
      capturedAt: iso(at),
    });
  checkpoint(0, null);
  turns.forEach((turn, index) => {
    const ordinal = index + 1;
    const runId = `run-${ordinal}`;
    const nodeId = `node-${ordinal}`;
    const status = turn.status ?? "completed";
    const seconds = turn.seconds ?? 95;
    const ended = status === "running" ? null : iso(at + seconds * 1000);
    const push = (id: string, when: number, item: Json) => {
      const full = {
        id,
        threadId: THREAD,
        runId,
        nodeId,
        providerThreadId: null,
        providerTurnId: null,
        nativeItemRef: null,
        parentItemId: null,
        ordinal: ordinal * 1000 + items.length,
        status: "completed",
        title: null,
        startedAt: iso(when),
        completedAt: iso(when + 900),
        updatedAt: iso(when + 900),
        ...item,
      };
      items.push({ position: items.length, visibility: "local", sourceThreadId: THREAD, sourceItemId: id, item: full });
    };
    push(`user-${ordinal}`, at, {
      type: "user_message",
      createdBy: "user",
      creationSource: "web",
      messageId: `user-${ordinal}`,
      inputIntent: "turn_start",
      text: turn.user,
      attachments: [],
      ...turn.message,
    });
    turn.steps.forEach((step, place) => {
      const id = `item-${ordinal}-${place}`;
      const item = stepItem(step);
      const streaming = item.streaming === true ? { status: "running", completedAt: null } : {};
      const message = item.type === "assistant_message" ? { messageId: id } : {};
      push(id, at + Math.round(((place + 1) / (turn.steps.length + 1)) * seconds * 1000), { ...message, ...streaming, ...item });
    });
    runs.push({
      id: runId,
      threadId: THREAD,
      ordinal,
      providerInstanceId: "codex",
      modelSelection: { instanceId: "codex", model: "gpt-5.5" },
      providerThreadId: null,
      userMessageId: `user-${ordinal}`,
      rootNodeId: nodeId,
      activeAttemptId: `attempt-${ordinal}`,
      status,
      queuePosition: null,
      requestedAt: iso(at),
      startedAt: iso(at),
      completedAt: ended,
      checkpointId: null,
      contextHandoffId: null,
    });
    attempts.push({
      id: `attempt-${ordinal}`,
      runId,
      attemptOrdinal: 1,
      rootNodeId: nodeId,
      providerInstanceId: "codex",
      providerThreadId: SESSION,
      providerTurnId: `turn-${ordinal}`,
      reason: "initial",
      status,
      startedAt: iso(at),
      completedAt: ended,
    });
    providerTurns.push({
      id: `turn-${ordinal}`,
      providerThreadId: SESSION,
      nodeId,
      runAttemptId: `attempt-${ordinal}`,
      nativeTurnRef: null,
      ordinal,
      status,
      startedAt: iso(at),
      completedAt: ended,
    });
    at += (seconds + 240) * 1000;
    if (ended) checkpoint(ordinal, runId);
  });
  return JSON.stringify({
    thread: {
      createdBy: "user",
      creationSource: "web",
      id: THREAD,
      projectId: "sample-project",
      title: "Sample",
      providerInstanceId: "codex",
      modelSelection: { instanceId: "codex", model: "gpt-5.5" },
      runtimeMode: "full-access",
      interactionMode: "default",
      branch: null,
      worktreePath: null,
      pullRequests: [],
      activeProviderThreadId: SESSION,
      lineage: { parentThreadId: null, relationshipToParent: null, rootThreadId: THREAD },
      forkedFrom: null,
      createdAt: iso(START),
      updatedAt: iso(at),
      archivedAt: null,
      settledOverride: null,
      settledAt: null,
      snoozedUntil: null,
      snoozedAt: null,
      lastVisitedAt: iso(at),
      deletedAt: null,
    },
    runs,
    attempts,
    nodes,
    subagents: [],
    providerSessions: [],
    providerThreads: [
      {
        id: SESSION,
        driver: "codex",
        providerInstanceId: "codex",
        providerSessionId: "sample-session",
        appThreadId: THREAD,
        ownerNodeId: null,
        nativeThreadRef: null,
        nativeConversationHeadRef: null,
        status: "idle",
        firstRunOrdinal: turns.length ? 1 : null,
        lastRunOrdinal: turns.length || null,
        handoffIds: [],
        forkedFrom: null,
        createdAt: iso(START),
        updatedAt: iso(at),
      },
    ],
    providerTurns,
    runtimeRequests: [],
    messages: [],
    plans: [],
    turnItems: items.map((row) => row.item),
    checkpointScopes: [],
    checkpoints,
    contextHandoffs: [],
    contextTransfers: [],
    visibleTurnItems: items,
    updatedAt: iso(at),
  });
}
