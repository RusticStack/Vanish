// A chat with many kinds of things a chat can show.
import type { Step, Turn } from "./build";

const item = (type: string, rest: Record<string, unknown>): Step => ({ item: { type, ...rest } });
const record = (kind: string, contextId: string, label: string, rest: Record<string, unknown>) => ({ version: 1, kind, contextId, label, ...rest });

const chart = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAKAAAABAAQMAAACnRe7sAAAABlBMVEUXFxc7gvbR7wjJAAAAJklEQVR42mNgGIKA+f//AyNNEMYZFSQkCMNDXxBZYCgJgiVGhiAAqby+Mt8/aEMAAAAASUVORK5CYII=";

const diagram = `The queue and the worker, as they are now:

\`\`\`mermaid
flowchart LR
  Message --> Queue
  Queue --> Worker
  Worker --> Agent
  Agent -->|answer| Chat
\`\`\`

![Load of the worker](${chart})

A pull request says how it stands: [#42](https://github.com/acme/harbor-api/pull/42).`;

const plan = `# Move the queue into its own crate

The queue is used by two programs.

1. Make the crate
2. Move \`queue.rs\`
3. Change both callers

## Not part of this

- The worker
- The settings`;

const carried = {
  version: 1,
  records: [
    record("terminal", "c1", "Terminal 1 lines 3 to 5", {
      terminalId: "terminal-1",
      terminalLabel: "Terminal 1",
      lineStart: 3,
      lineEnd: 5,
      text: "error[E0308]: mismatched types\n  --> src/queue.rs:41:9\n   | expected `usize`, found `u32`",
    }),
    record("mention", "c2", "queue.rs", { path: "src/queue.rs" }),
    record("review_comment", "c3", "worker.rs L12 to L15", {
      sectionId: "unstaged",
      sectionTitle: "Unstaged",
      filePath: "src/worker.rs",
      startIndex: 0,
      endIndex: 1,
      rangeLabel: "L12 to L15",
      text: "Drop this **whole** branch.",
      diff: "@@ -12,2 +12,1 @@\n-    drain_all();\n     next();",
      fenceLanguage: "diff",
    }),
    record("thread", "c4", "Seed the database", { environmentId: "local", threadId: "seed", title: "Seed the database with sample orchards" }),
  ],
};

export const events: Turn[] = [
  {
    user: "Show every kind of event.",
    steps: [
      { tool: "open", input: { url: "https://example.com" }, output: { content: [{ type: "text", text: "Opened." }] } },
      item("user_input_request", {
        requestId: "request-1",
        questions: [{ id: "database", header: "Tests", question: "Which database should the tests use?", options: [{ label: "SQLite", description: "Nothing to start", value: "SQLite" }, { label: "Postgres", description: "The one of production", value: "Postgres" }] }],
        questionAnswer: { requestId: "request-1", answers: { database: "SQLite" }, attachmentsByQuestionId: {} },
      }),
      item("approval_request", { requestId: "request-2", requestKind: "command", prompt: "npm run migrate", status: "cancelled" }),
      item("system_notice", { message: "The model is busy, trying again in 20 s", level: "warning" }),
      item("notification", { source: { kind: "system" }, outcome: "updated", summary: "Vanish restarted and resumed this turn", detail: "Continue where you left off." }),
      item("subagent", { subagentId: "agent-1", origin: "provider_native", driver: "claudeAgent", providerInstanceId: "claude", childThreadId: "agent-review", title: "Review the public API", prompt: "Read the public API and say what is missing.", progress: null, result: "Three callers use the old names." }),
      item("subagent", { subagentId: "agent-2", origin: "provider_native", driver: "claudeAgent", providerInstanceId: "claude", childThreadId: "agent-reader", title: "Update the docs", prompt: "Update the docs.", progress: null, result: "The page does not exist.", status: "failed" }),
      item("compaction", { driver: "claudeAgent", title: "Context compacted", beforeTokenCount: 182_000, afterTokenCount: 24_000 }),
      item("thread_created", { title: "Write the setup guide", targetThreadId: "docs", targetRunId: null, targetProviderInstanceId: "codex", targetModel: "gpt-5.5" }),
      item("link_request", { title: "http://127.0.0.1:4100", url: "http://127.0.0.1:4100", reason: "Run the suite there.", hint: "Studio", requestedAccess: "full-access", linkStatus: "linked", linkedEnvironmentId: "studio", linkedLabel: "Studio", linkedAccess: "full-access" }),
      item("secret_request", { label: "GitHub token", reason: "Used as GH_TOKEN.", url: "https://github.com/settings/tokens", secretStatus: "saved" }),
      { say: diagram },
    ],
  },
  {
    user: "Why does [Terminal 1 lines 3 to 5](vanish-context://v1/terminal/c1) fail since [queue.rs](vanish-context://v1/mention/c2)? See [Seed the database](vanish-context://v1/thread/c4) and [an old excerpt](vanish-context://v1/terminal/gone).",
    message: { context: carried },
    steps: [{ say: "The types differ. This is how I would change it." }, item("proposed_plan", { planId: "plan-1", markdown: plan, streaming: false })],
  },
  {
    user: Array.from({ length: 30 }, (_, line) => `Line ${line + 1} of a long message that somebody pasted from a log file.`).join("\n"),
    status: "interrupted",
    steps: [{ say: "I read it line by line." }, item("run_interrupt_result", { title: "Interrupted", message: "Stopped to free the port.", status: "interrupted" })],
  },
  {
    user: "And now the other one.",
    status: "failed",
    steps: [
      { run: "bun test", output: "12 pass", exitCode: 0 },
      item("error", { title: "Usage limit reached", status: "failed", failure: { class: "usage_limit", message: "Your plan resets at 14:00.", code: null, retryable: true, resetAt: null } }),
    ],
  },
];
