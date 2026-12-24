// Events as JSON. Each builder gives what the server would have stored.
export const at = "2026-01-01T00:00:00.000Z";
let serial = 0;
const event = (type: string, threadId: string, payload: any, runId?: string) => ({
  id: `event:seed:${++serial}`,
  type,
  threadId,
  ...(runId === undefined ? {} : { runId }),
  occurredAt: at,
  payload,
});
const selection = (instance: string, model: string) => ({ instanceId: instance, model });

export const thread = (id: string, over: any = {}) => {
  const instance = over.providerInstanceId ?? "codex";
  return event("thread.created", id, {
    id,
    projectId: "project:recorded",
    title: id,
    providerInstanceId: instance,
    modelSelection: selection(instance, instance === "codex" ? "gpt-5.4" : "claude-model-0"),
    runtimeMode: "full-access",
    interactionMode: "default",
    branch: null,
    worktreePath: null,
    createdBy: "user",
    creationSource: "web",
    activeProviderThreadId: null,
    lineage: { rootThreadId: id, parentThreadId: null, relationshipToParent: null },
    forkedFrom: null,
    createdAt: at,
    updatedAt: at,
    archivedAt: null,
    settledOverride: null,
    settledAt: null,
    lastVisitedAt: null,
    deletedAt: null,
    ...over,
  });
};

/** A run with its message, root node and, once ended, its answer. */
export const run = (threadId: string, ordinal: number, over: any = {}) => {
  const id = over.id ?? `run:${threadId}:${ordinal}`;
  const { prompt = `Prompt ${ordinal}`, answer, ...rest } = over;
  const status = over.status ?? "completed";
  const ended = !["queued", "starting", "running", "waiting", "preparing"].includes(status);
  const minute = String(ordinal).padStart(2, "0");
  const started = `2026-01-01T00:${minute}:00.000Z`;
  const completed = ended ? `2026-01-01T00:${minute}:30.000Z` : null;
  const node = `node:${id}`;
  const messageId = `message:${id}`;
  const base = {
    threadId,
    runId: id,
    nodeId: node,
    providerThreadId: null,
    providerTurnId: null,
    nativeItemRef: null,
    parentItemId: null,
    title: null,
    startedAt: started,
    completedAt: completed ?? started,
    updatedAt: completed ?? started,
  };
  const events = [
    event(
      "message.updated",
      threadId,
      {
        createdBy: "user",
        creationSource: "web",
        id: messageId,
        threadId,
        runId: id,
        nodeId: node,
        role: "user",
        text: prompt,
        attachments: [],
        streaming: false,
        createdAt: started,
        updatedAt: started,
      },
      id,
    ),
    event(
      "run.created",
      threadId,
      {
        id,
        threadId,
        ordinal,
        providerInstanceId: "codex",
        modelSelection: selection("codex", "gpt-5.4"),
        providerThreadId: null,
        userMessageId: messageId,
        rootNodeId: node,
        activeAttemptId: null,
        status,
        requestedAt: started,
        startedAt: status === "queued" ? null : started,
        completedAt: completed,
        checkpointId: null,
        contextHandoffId: null,
        ...rest,
      },
      id,
    ),
    event(
      "node.updated",
      threadId,
      {
        id: node,
        threadId,
        runId: id,
        parentNodeId: null,
        rootNodeId: node,
        kind: "root_turn",
        status: ended ? status : status === "queued" ? "pending" : "running",
        countsForRun: true,
        providerThreadId: null,
        providerTurnId: null,
        nativeItemRef: null,
        runtimeRequestId: null,
        checkpointScopeId: null,
        startedAt: started,
        completedAt: completed,
      },
      id,
    ),
    event(
      "turn-item.updated",
      threadId,
      {
        ...base,
        id: `item:user:${id}`,
        ordinal: ordinal * 100,
        status: "completed",
        type: "user_message",
        createdBy: "user",
        creationSource: "web",
        messageId,
        inputIntent: "turn_start",
        text: prompt,
        attachments: [],
      },
      id,
    ),
  ];
  if (answer !== undefined) {
    const answerId = `message:answer:${id}`;
    events.push(
      event(
        "message.updated",
        threadId,
        {
          createdBy: "agent",
          creationSource: "provider",
          id: answerId,
          threadId,
          runId: id,
          nodeId: node,
          role: "assistant",
          text: answer,
          attachments: [],
          streaming: false,
          createdAt: completed ?? started,
          updatedAt: completed ?? started,
        },
        id,
      ),
      event(
        "turn-item.updated",
        threadId,
        {
          ...base,
          id: `item:answer:${id}`,
          ordinal: ordinal * 100 + 90,
          status: "completed",
          type: "assistant_message",
          messageId: answerId,
          text: answer,
          streaming: false,
        },
        id,
      ),
    );
  }
  return events;
};

export const item = (threadId: string, ordinal: number, runId: string, over: any) =>
  event(
    "turn-item.updated",
    threadId,
    {
      id: `item:${over.type}:${runId}:${ordinal}`,
      threadId,
      runId,
      nodeId: `node:${runId}`,
      providerThreadId: null,
      providerTurnId: null,
      nativeItemRef: null,
      parentItemId: null,
      ordinal,
      status: "completed",
      title: null,
      startedAt: at,
      completedAt: at,
      updatedAt: at,
      ...over,
    },
    runId,
  );

export const other = event;
