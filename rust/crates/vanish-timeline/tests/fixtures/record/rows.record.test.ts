// Writes ../rows.jsonl.gz: recorded thread projections and the rows the web app
// derives from them. Run through rows.config.ts.
import { it } from "@effect/vitest";
import * as Contracts from "@t3tools/contracts";
import * as DateTime from "effect/DateTime";
import * as Schema from "effect/Schema";
import { mSource } from "gt-react";

import * as session from "../../../../../../apps/web/src/session-logic.ts";
import * as logic from "../../../../../../apps/web/src/components/chat/MessagesTimeline.logic.ts";
import { buildToolCallExpandedBody } from "../../../../../../apps/web/src/components/chat/TimelineWorkEntryRow.logic.ts";
import {
  deriveAvailableRevertTurnCounts,
  deriveTimelineWorking,
  hasThreadStartCheckpoint,
} from "../../../../../../apps/web/src/components/ChatView.logic.ts";
import { formatChatTimestampTooltip, formatShortTimestamp } from "../../../../../../apps/web/src/timestampFormat.ts";
import { workEntryIconName } from "../../../../../../packages/client-runtime/src/work-log/entryIcon.ts";
import * as presentation from "../../../../../../packages/client-runtime/src/work-log/presentation.ts";
import { getQuestionTextPreview } from "../../../../../../packages/client-runtime/src/work-log/userInput.ts";
import { resolveUserMessageDelivery, resolveUserMessagePresentation } from "../../../../../../packages/client-runtime/src/userMessage.ts";
import * as execution from "../../../../../../packages/client-runtime/src/state/threadExecution.ts";
import { resolveThreadWorkingStartedAt } from "../../../../../../packages/client-runtime/src/state/models.ts";
import { deriveThreadCheckpointSummaries } from "../../../../../../packages/client-runtime/src/state/threadCheckpoints.ts";
import { derivePendingBackgroundWork } from "../../../../../../packages/shared/src/orchestrationV2PendingBackgroundWork.ts";

const fs = process.getBuiltinModule("node:fs");
const zlib = process.getBuiltinModule("node:zlib");
const path = process.getBuiltinModule("node:path");
const here = import.meta.dirname;
const source = path.resolve(here, "../../../../vanish-core/tests/fixtures/projections.jsonl.gz");
const out = path.resolve(here, "../rows.jsonl.gz");
const ROOT = "/repo";

const decode = Schema.decodeUnknownSync(
  Schema.toCodecJson((Contracts as any).OrchestrationV2ThreadProjection),
);

const clean = (value: any): any =>
  JSON.parse(JSON.stringify(value, (_, v) => (v === null || v === false ? undefined : v)) ?? "null");

function entry(e: any) {
  const label = e.questionAnswer
    ? getQuestionTextPreview(e.questionAnswer) || logic.workEntryDisplayLabel(e, ROOT, mSource)
    : logic.workEntryDisplayLabel(e, ROOT, mSource);
  return {
    id: e.id,
    label,
    icon: workEntryIconName(e),
    tone: e.tone,
    status: e.toolLifecycleStatus,
    failed: presentation.workEntryDisplayIndicatesToolFailure(e),
    body: buildToolCallExpandedBody(e, ROOT, label, presentation.workEntryViewedImagePath(e), mSource),
  };
}

function row(r: any) {
  const base: any = { key: r.id, kind: r.kind, cw: r.continuesWorkLog, end: r.historyEndOrdinal };
  switch (r.kind) {
    case "message": {
      const m = r.message;
      const item = r.projectedItem?.item;
      const user = m.role === "user" ? resolveUserMessagePresentation(m) : null;
      const delivery = m.role === "user" && item ? resolveUserMessageDelivery({ intent: m.inputIntent, status: item.status, continuesSteer: r.continuesSteer === true }) : null;
      return {
        ...base,
        role: m.role,
        text: user ? user.text : m.text,
        streaming: m.streaming,
        showMeta: r.showAssistantMeta,
        metaBelow: r.assistantMetaBelow,
        suppressEmpty: r.suppressEmptyResponse,
        copy: r.showAssistantCopyButton,
        copyStreaming: r.assistantCopyStreaming,
        revert: r.revertTurnCount,
        gNext: r.groupedWithNext,
        gPrev: r.groupedWithPrevious,
        contSteer: r.continuesSteer,
        author: user?.attribution ?? (user ? "you" : undefined),
        delivery: delivery?.state,
      };
    }
    case "assistant-meta":
      return { ...base, copy: r.showAssistantCopyButton, copyStreaming: r.assistantCopyStreaming };
    case "work":
      return {
        ...base,
        entries: r.groupedEntries.map(entry),
        expandedToolGroup: r.isExpandedToolGroup,
        displayLabel: r.displayLabel,
      };
    case "work-live":
      return {
        ...base,
        entry: entry(r.entry),
        label: logic.liveWorkEntryLabel(r.entry, ROOT, r.active, mSource, false),
        entries: r.groupedEntries.map(entry),
        groupId: r.groupId,
        expanded: r.expanded,
        active: r.active,
        thought: r.thought ? presentation.liveThoughtLine(r.thought.detail ?? "") || undefined : undefined,
      };
    case "work-toggle":
      return {
        ...base,
        runId: r.runId,
        groupId: r.groupId,
        hiddenCount: r.hiddenCount,
        expanded: r.expanded,
        summary: r.summary,
        summaryKind: r.summaryKind,
        icon: r.toolIcon === undefined ? undefined : true,
        surface: r.toolSurface,
        sourceKey: r.toolSourceKey,
        hasFailure: r.hasFailure,
      };
    case "thinking":
      return { ...base, label: r.label, groupId: r.groupId, expanded: r.expanded };
    case "working":
      return { ...base, createdAt: r.createdAt, agents: r.agents, compacting: r.compacting };
    case "viewed-images":
      return { ...base, images: r.images };
    case "turn-fold":
      return { ...base, foldId: r.runId, label: r.label, expanded: r.expanded, agents: r.agents, deferred: r.deferredWorkItemIds };
    case "attempt-fold":
      return { ...base, runId: r.runId, attemptId: r.attemptId, label: r.label, expanded: r.expanded, deferred: r.deferredWorkItemIds };
    case "context-compaction":
      return {
        ...base,
        label: r.label,
        tokens: r.tokenCounts,
        active: r.active,
        title: r.title,
        compacted: r.compacted,
        failed: r.failed,
        failure: r.failure,
      };
    case "event":
      return {
        ...base,
        item: r.projectedItem.item.id,
        subagents: r.subagents?.map((s: any) => s.item.id),
        disclosure: r.agentDisclosure,
        summary: r.resourceSummary,
        stoppedBy: r.stoppedBy,
      };
    case "proposed-plan":
      return { ...base, planId: r.proposedPlan.id, status: r.proposedPlan.status };
    case "html-render":
      return { ...base, render: r.htmlRender };
    case "sent-message":
      return { ...base, text: r.text };
    case "mcp-app":
      return { ...base, itemId: r.itemId, revision: r.revision, app: r.mcpApp };
    default:
      return base;
  }
}

interface View {
  readonly visibility?: "showAll" | "hideSuccessful" | "hideAll" | "zen";
  readonly open?: boolean;
}

function derive(json: any, view: View) {
  const projection: any = decode(json);
  const activity = execution.deriveThreadActivityRun(projection);
  const runtime = execution.deriveThreadStructureRuntime(projection);
  const runlessStartedAt = execution.deriveRunlessWorkStartedAt(projection);
  const phase = session.derivePhase(runtime);
  const isWorking = deriveTimelineWorking({ phase, isSendBusy: false, isCompacting: false, runlessWorkStartedAt: runlessStartedAt });
  const activeStartedAt =
    resolveThreadWorkingStartedAt({ latestRun: activity, runtime }) ?? runlessStartedAt;
  const entries = session.deriveTimelineEntriesFromVisibleTurnItems({
    visibleTurnItems: projection.visibleTurnItems,
    optimisticMessages: [],
    attempts: projection.attempts,
    nodes: projection.nodes,
    plans: projection.plans,
    resolve: mSource,
    locale: "en-US",
  });
  const approvals = new Set(
    projection.runtimeRequests
      .filter((r: any) => r.status === "pending" && !["user_input", "auth_refresh", "dynamic_tool_call"].includes(r.kind))
      .map((r: any) => r.id),
  );
  const expandedRunIds = new Set<string>();
  const expandedAttemptIds = new Set<string>();
  const expandedWorkGroupIds = new Set<string>();
  const input = () => ({
    timelineEntries: entries,
    pendingApprovalRequestIds: approvals as any,
    latestRun: activity,
    runningRunId: runtime?.activeRunId ?? null,
    expandedRunIds: expandedRunIds as any,
    expandedAttemptIds: expandedAttemptIds as any,
    expandedWorkGroupIds,
    isWorking,
    runlessWorkActive: runlessStartedAt !== null,
    activeTurnStartedAt: activeStartedAt,
    turnDiffSummaries: deriveThreadCheckpointSummaries(projection) as any,
    supportsConversationRollback: true,
    threadStartCheckpointAvailable: hasThreadStartCheckpoint(projection, false),
    availableRevertTurnCounts: deriveAvailableRevertTurnCounts(projection),
    toolCallVisibility: view.visibility ?? "showAll",
    resolve: mSource,
    locale: "en-US",
  });
  let rows = logic.deriveMessagesTimelineRows(input());
  if (view.open) {
    for (let pass = 0; pass < 3; pass += 1) {
      for (const r of rows as any[]) {
        if (r.kind === "turn-fold") expandedRunIds.add(r.runId);
        if (r.kind === "attempt-fold") expandedAttemptIds.add(r.attemptId);
        if (r.groupId) expandedWorkGroupIds.add(r.groupId);
        if (r.agents?.groupId) expandedWorkGroupIds.add(r.agents.groupId);
        if (r.agentDisclosure) expandedWorkGroupIds.add(r.agentDisclosure.groupId);
      }
      rows = logic.deriveMessagesTimelineRows(input());
    }
  }
  return {
    view: {
      visibility: view.visibility ?? "showAll",
      runs: [...expandedRunIds].sort(),
      attempts: [...expandedAttemptIds].sort(),
      groups: [...expandedWorkGroupIds].sort(),
    },
    working: clean({ isWorking, startedAt: activeStartedAt, runningRunId: runtime?.activeRunId }),
    rows: (rows as any[]).map((r) => clean(row(r))),
  };
}

// A recorded chat cut off part way, with the run of its last item still working.
function cut(json: any, length: number) {
  const items = json.visibleTurnItems.slice(0, length);
  const last = items.at(-1).item;
  const run = json.runs.find((r: any) => r.id === last.runId);
  if (!run) return null;
  const ids = new Set(items.map((row: any) => row.item.id));
  const live = (item: any) =>
    item.id !== last.id
      ? item
      : {
          ...item,
          status: "running",
          completedAt: null,
          ...(item.type === "assistant_message" || item.type === "reasoning" ? { streaming: true } : {}),
        };
  return {
    ...json,
    visibleTurnItems: items.map((row: any) => ({ ...row, item: live(row.item) })),
    turnItems: json.turnItems.filter((item: any) => ids.has(item.id)).map(live),
    runs: json.runs
      .filter((r: any) => r.ordinal <= run.ordinal)
      .map((r: any) => (r.id === run.id ? { ...r, status: "running", completedAt: null } : r)),
    providerThreads: json.providerThreads.map(({ pendingBackgroundTasks: _, ...thread }: any) => thread),
  };
}

// Item kinds and tools the recordings do not reach, as hand-written turns on a
// recorded thread. Each inner list is one stretch of work between two answers.
function syntheticChats(base: any): [string, any][] {
  const run = base.runs[0];
  const at = (second: number) => new Date(Date.UTC(2026, 6, 2, 9, 0, second)).toISOString();
  const ok = (data: unknown) => ({ content: [{ type: "text", text: JSON.stringify(data) }] });
  const no = (text: string) => ({ isError: true, content: [{ type: "text", text }] });
  const command = (input: string, extra: object = {}) => ({ type: "command_execution", input, output: "done\n", exitCode: 0, ...extra });
  const tool = (toolName: string, input: unknown, output?: unknown, extra: object = {}) => ({
    type: "dynamic_tool",
    toolName,
    input,
    ...(output === undefined ? {} : { output }),
    ...extra,
  });
  const t3 = (name: string, input: unknown, output?: unknown, extra: object = {}) =>
    tool("mcp__t3-code__" + name, input, output, extra);
  const notice = (source: object, outcome: string, summary: string) => ({ type: "notification", source, outcome, summary });
  const pr = { url: "https://github.com/o/r/pull/12" };
  const failed = { status: "failed" };
  const source = { key: "plugin:github", name: "GitHub", kind: "integration" };
  const groups: [string, object[][]][] = [
    [
      "commands",
      [
        [command("cat src/a.ts"), command("sed -n '1,20p' src/b.ts"), command("head -n 5 README.md")],
        [command("rg -n foo src"), command("grep -rn \"bar baz\" . | head"), command("find . -name '*.ts'"), command("ls -la src")],
        [command("/bin/bash -lc 'git status --short'"), command("git diff --stat && git log --oneline -3"), command("git commit -m \"x\"")],
        [command("powershell.exe -NoProfile -Command \"Get-Content -Path .\\notes.txt\""), command("cmd /c type a.txt"), command("pwsh -c \"Select-String -Pattern todo *.md\"")],
        [command("cd /repo && npm test", { output: "1 failed\n", exitCode: 1, status: "failed" }), command("echo hi > out.txt"), command("curl -s https://example.com/api")],
        [command("python3 - <<'EOF'\nprint(1)\nEOF"), command("node -e 'console.log(1)'"), command("mkdir -p a/b"), command("rm -rf build")],
        [command("make", { output: "Error: boom\n", exitCode: 2 }), command("sleep 5", { monitor: true }), command("true", { output: "", description: "Check nothing" })],
        [command("FOO=1 BAR=2 cargo build --release"), command("sudo -n timeout 10 env X=1 jq . a.json"), command("wc -l src/a.ts; stat src/b.ts")],
        [command("nl -ba /repo/src/c.ts | sed -n '3,9p'"), command("apply_patch <<'P'\n*** Begin Patch\n*** End Patch\nP"), command("gh pr create --fill")],
      ],
    ],
    [
      "vanish tools",
      [
        [t3("link_pull_request", pr, ok(pr)), t3("watch_pull_request", pr, ok(pr)), t3("unwatch_pull_request", { number: 12 }, ok({ ...pr, wasWatching: true }))],
        [t3("link_pull_requests", { urls: [pr.url] }, ok({ linked: [pr] })), t3("unlink_pull_request", pr, no("nope"), failed), t3("watch_pull_request", pr)],
        [t3("t3_create_threads", { threads: [{ prompt: "a" }, { prompt: "b" }] }, ok({ threads: [{ threadId: "t1" }, { threadId: "t2" }] }))],
        [t3("t3_send_message", { threadId: "t1", message: "hi" }, ok({ threadId: "t1" })), t3("t3_thread_read", { threadId: "t1" }, ok({ threadId: "t1" })), t3("t3_thread_wait", { threadId: "t1" }, ok({ threadId: "t1", status: "completed" }))],
        [t3("delegate_task", { task: "x" }, ok({ taskId: "k1" })), t3("t3_task_status", { taskId: "k1" }, ok({ taskId: "k1" })), t3("t3_thread_interrupt", { threadId: "t1" }, ok({ threadId: "t1" }))],
        [t3("preview_open", { url: "http://localhost:3000" }, ok({})), t3("preview_act", { action: "click", target: "#a" }, ok({})), t3("preview_snapshot", {}, ok({})), t3("device_open", { platform: "android" }, ok({}))],
        [t3("schedule_task", { prompt: "p", schedule: { type: "interval", everyMinutes: 5 } }, ok({ taskId: "s1" })), t3("list_scheduled_tasks", {}, ok({ tasks: [] })), t3("t3_queue", { action: "list" }, ok({ items: [] }))],
        [t3("t3_worktree_handoff", { worktreePath: "/repo/w" }, ok({ worktreePath: "/repo/w" })), t3("t3_project_list", {}, ok({ projects: [] })), t3("t3_pending_request", { action: "list" }, ok({}))],
        [t3("html_preview", { html: "<p>" }, ok({})), t3("t3_search_tools", { query: "thread" }, ok({})), tool("t3-code.t3_list_threads", {}, ok({ threads: [] })), tool("t3code \u00b7 t3_capabilities", {}, ok({}))],
        [t3("html_render", { title: "Chart" }, ok({ htmlRender: { attachmentId: "att-1", title: "  Chart  ", height: 3000.4, heights: [[400, 500], [200, 90]] } }))],
        [t3("send_to_user", { message: "Done and dusted" }, ok({ sentMessage: "Done and dusted" })), t3("send_to_user", { message: "x" }, no("refused"), failed)],
      ],
    ],
    [
      "provider tools",
      [
        [tool("Read", { file_path: "/repo/src/a.ts" }), tool("Read", { file_path: "/repo/src/b.ts", offset: 1, limit: 3 }), tool("Edit", { file_path: "/repo/src/a.ts", old_string: "a", new_string: "b" }), tool("Write", { file_path: "/elsewhere/c.ts", content: "c" })],
        [tool("Grep", { pattern: "todo", path: "/repo/src" }), tool("Glob", { pattern: "**/*.ts" }), tool("LS", { path: "/repo" }), tool("TodoWrite", { todos: [] }), tool("Skill", { skill: "frontend-design" })],
        [tool("WebFetch", { url: "https://example.com/a", prompt: "p" }), tool("WebSearch", { query: "rust" }), tool("Task", { description: "look", prompt: "p" }), tool("ToolSearch", { query: "x" })],
        [tool("AskUserQuestion", { questions: [] }), tool("ExitPlanMode", { plan: "p" }), tool("BashOutput", { bash_id: "b" }), tool("NotebookEdit", { notebook_path: "/repo/n.ipynb" }), tool("TaskStop", { task_id: "b" })],
        [tool("mcp__github__search_issues", { q: "x" }, ok({ items: [] })), tool("github.get_me", {}, no("401 Unauthorized"), failed), tool("mcp__claude_ai_Slack__send", { text: "x" })],
        [tool("search", { q: "x" }, ok({}), { toolSource: source }), tool("click", { x: 1 }, ok({}), { toolSource: { key: "b", name: "Browser", kind: "browser" }, toolSurface: "browser" }), tool("open", {}, ok({}), { toolSource: source, toolSurface: "computer", toolIcon: { _tag: "website", pageUrl: "https://a.example" } })],
        [tool("view_image", { path: "/repo/shot.png" }, ok({}), { viewedImagePath: "/repo/shot.png", viewedImageDimensions: { width: 10, height: 20 } }), tool("Read", { file_path: "/repo/other.jpg" })],
        [tool("mcp__shop__open_cart", { a: 1 }, ok({ t3McpApp: { attachmentId: "att-2", server: "shop", tool: "open_cart", resourceUri: "ui://cart" } }))],
        [tool("js", { code: "1" }, ok({})), tool("exec_command", { cmd: "ls" }, "output"), tool("apply_patch", { input: "*** Begin Patch" }), tool("update_plan", { plan: [] })],
        [{ type: "file_change", fileName: "/repo/src/a.ts", additions: 2, deletions: 1, diffStr: "@@ -1 +1,2 @@\n-a\n+b\n+c" }, { type: "file_change", fileName: "/repo/src/new.ts", operation: "create", newStr: "x" }, { type: "file_change", fileName: "src/b.ts", oldStr: "a", newStr: "b" }],
        [{ type: "file_search", pattern: "todo", results: [{ fileName: "/repo/src/a.ts", line: 3, preview: "todo" }] }, { type: "web_search", patterns: ["rust", "cargo"], results: [{ title: "Rust", url: "https://rust-lang.org" }] }],
      ],
    ],
    [
      "notices",
      [
        [{ type: "reasoning", text: "**Planning**\n\nI will look. Then more.", streaming: false }, command("ls"), { type: "reasoning", text: "Checking the result.", streaming: false }],
        [{ type: "system_notice", message: "Model switched", level: "info" }, { type: "system_notice", message: "Rate limited" }, { type: "system_notice", message: "Heads up", level: "warning" }],
        [{ type: "error", failure: { class: "provider_error", message: "Overloaded", code: null, retryable: true }, status: "failed" }, { type: "error", failure: { class: "transport_error", message: "Connection reset", code: "ECONNRESET", retryable: false }, status: "completed" }],
        [{ type: "compaction", driver: "codex", beforeTokenCount: 150000, afterTokenCount: 2500000 }],
        [{ type: "compaction", driver: "claudeAgent", summary: "kept the plan", status: "failed" }],
        [notice({ kind: "monitor", pullRequest: { host: "github.com", repository: "o/r", number: 12, watchStartedAt: at(0), headSha: null } }, "completed", "Checks passed on #12")],
        [notice({ kind: "command" }, "failed", "npm test exited 1"), notice({ kind: "subagent" }, "completed", "Reviewer finished"), notice({ kind: "background_task" }, "completed", "Task done"), notice({ kind: "system" }, "completed", "Thread moved")],
        [{ type: "approval_request", requestId: "req-1", requestKind: "command", prompt: "rm -rf build" }, { type: "approval_request", requestId: "req-2", requestKind: "file-change", prompt: "Edit a.ts", status: "waiting" }],
        [{ type: "user_input_request", requestId: "req-3", questions: [{ id: "q1", header: "H", question: "Which one?", options: [{ label: "A", description: "First" }] }], questionAnswer: { requestId: "req-3", answers: { q1: "A" }, attachmentsByQuestionId: {} } }],
        [{ type: "todo_list", planId: "plan-1", steps: [{ id: "s1", text: "One", status: "completed" }, { id: "s2", text: "Two", status: "running" }], explanation: "why" }],
        [{ type: "proposed_plan", planId: "plan-2", markdown: "# Plan\n\n1. x", streaming: false }],
        [{ type: "thread_created", targetThreadId: "t9", targetRunId: null, targetProviderInstanceId: "codex", targetModel: "m" }],
        [{ type: "run_interrupt_request", message: "Stop" }, { type: "run_interrupt_result", message: "Stopped", status: "interrupted" }],
      ],
    ],
  ];
  const user = base.visibleTurnItems.find((r: any) => r.item.type === "user_message")?.item;
  if (!run || !user) return [];
  return groups.map(([name, stretches]) => {
    let ordinal = 0;
    const items: any[] = [];
    const add = (runId: string, fields: any) => {
      ordinal += 1;
      items.push({
        id: "syn:" + ordinal,
        threadId: base.thread.id,
        runId,
        nodeId: null,
        providerThreadId: null,
        providerTurnId: null,
        nativeItemRef: null,
        parentItemId: null,
        ordinal: ordinal * 10,
        status: "completed",
        title: null,
        startedAt: at(ordinal * 2),
        completedAt: at(ordinal * 2 + 1),
        updatedAt: at(ordinal * 2 + 1),
        ...fields,
      });
    };
    const half = Math.ceil(stretches.length / 2);
    [stretches.slice(0, half), stretches.slice(half)].forEach((turn, index) => {
      const runId = "syn-run-" + (index + 1);
      add(runId, { ...user, id: "syn:" + (ordinal + 1), ordinal: (ordinal + 1) * 10, runId, nodeId: null, providerThreadId: null, type: "user_message", messageId: "syn-user-" + index, inputIntent: "turn_start", text: "Go " + index, attachments: [] });
      turn.forEach((stretch, step) => {
        for (const fields of stretch) add(runId, fields);
        add(runId, { type: "assistant_message", messageId: "syn-answer-" + index + "-" + step, text: "Step " + step + " is done.", streaming: false });
      });
    });
    const runs = [1, 2].map((n) => ({
      ...run,
      id: "syn-run-" + n,
      ordinal: n,
      userMessageId: "syn-user-" + (n - 1),
      activeAttemptId: null,
      checkpointId: null,
      status: "completed",
      requestedAt: at(n),
      startedAt: at(n),
      completedAt: at(n * 100),
    }));
    return [
      name,
      {
        ...base,
        runs,
        attempts: [],
        nodes: [],
        subagents: [],
        providerTurns: [],
        runtimeRequests: [],
        messages: [],
        plans: [],
        checkpointScopes: [],
        checkpoints: [],
        contextHandoffs: [],
        contextTransfers: [],
        turnItems: items,
        visibleTurnItems: items.map((item, position) => ({ position, visibility: "local", sourceThreadId: base.thread.id, sourceItemId: item.id, item })),
      },
    ];
  });
}

it("records timeline rows", { timeout: 600_000 }, () => {
  const lines = zlib.gunzipSync(fs.readFileSync(source)).toString("utf8").split("\n").filter(Boolean);
  const written: string[] = [];
  const seen = new Set<string>();
  const failures: string[] = [];
  let projections = 0;
  const recordings: { test: string; json: any; everyCut?: boolean }[] = lines.flatMap((line) => {
    const recorded = JSON.parse(line);
    return Object.values<any>(recorded.reads?.threads ?? {}).map((thread) => ({
      test: recorded.test,
      json: thread?.snapshot?.projection,
    }));
  });
  const base = recordings.find((r) => r.json?.runs?.length && r.json.visibleTurnItems?.some((i: any) => i.item.type === "user_message"))!.json;
  for (const [name, json] of syntheticChats(base)) recordings.push({ test: "synthetic/" + name, json, everyCut: true });
  {
    for (const recorded of recordings) {
      const json = recorded.json;
      if (!json || !json.visibleTurnItems?.length) continue;
      // The same items twice add nothing.
      const signature = JSON.stringify([
        json.visibleTurnItems.map((r: any) => [r.item.type, r.item.status, r.item.title]),
        json.runs.map((r: any) => r.status),
      ]);
      if (seen.has(signature)) continue;
      seen.add(signature);
      projections += 1;
      const cases: [string, any, View[]][] = [
        ["full", json, [{}, { open: true }, { visibility: "zen" }, { visibility: "hideSuccessful" }, { visibility: "hideAll" }]],
      ];
      const n = json.visibleTurnItems.length;
      // One line per recorded chat; the cut chats are rebuilt from it by the test.
      written.push(JSON.stringify({ base: json }));
      const lengths = recorded.everyCut
        ? Array.from({ length: n }, (_, index) => index + 1)
        : [Math.ceil(n / 4), Math.ceil(n / 2), Math.ceil((n * 3) / 4), n - 1, n];
      for (const length of new Set(lengths)) {
        if (length < 1) continue;
        const partial = cut(json, length);
        if (partial) cases.push([`live-${length}`, partial, [{}, { open: true }]]);
      }
      for (const [name, projection, views] of cases) {
        try {
          const expected = views.map((view) => derive(projection, view));
          const decoded: any = decode(projection);
          written.push(
            JSON.stringify({
              test: recorded.test,
              name,
              cut: name === "full" ? undefined : Number(name.slice(5)),
              expected,
              diffs: clean(deriveThreadCheckpointSummaries(decoded)),
              background: clean(
                derivePendingBackgroundWork({
                  latestRun: execution.deriveLatestThreadRun(decoded)
                    ? decoded.runs.find((r: any) => r.id === execution.deriveLatestThreadRun(decoded)!.runId)
                    : null,
                  providerThreads: decoded.providerThreads,
                  turnItems: decoded.turnItems,
                  activeProviderThreadId: decoded.thread.activeProviderThreadId,
                  runs: decoded.runs,
                  pullRequests: decoded.thread.pullRequests,
                }),
              ),
              tasks: clean(session.findLatestTaskList(decoded)),
            }),
          );
        } catch (cause) {
          failures.push(`${recorded.test} ${name}: ${String(cause).slice(0, 400)}`);
        }
      }
    }
  }
  const instants = ["2026-01-01T00:00:00.000Z", "2026-03-29T00:59:59.000Z", "2026-03-29T01:00:00.000Z", "2026-12-23T12:05:00.000Z", "2026-07-02T21:30:00.000Z"];
  written.push(
    JSON.stringify({
      times: instants.map((at) => [
        Date.parse(at),
        formatShortTimestamp(at, "12-hour", "en-US"),
        formatShortTimestamp(at, "24-hour", "en-US"),
        // The tooltip's clock follows the machine's locale, so only its date part is kept.
        formatChatTimestampTooltip(at, "12-hour").split(", ")[1],
      ]),
    }),
  );
  fs.writeFileSync(out, zlib.gzipSync(written.join("\n") + "\n", { level: 9 }));
  process.stdout.write(`projections ${projections}, cases ${written.length - projections - 1}, failures ${failures.length}\n`);
  for (const failure of failures.slice(0, 10)) process.stdout.write(`${failure}\n`);
  process.stdout.write(`locale ${Intl.DateTimeFormat().resolvedOptions().locale}\n`);
});
