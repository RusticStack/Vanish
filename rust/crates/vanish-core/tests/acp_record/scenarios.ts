// Appended to AntigravityAdapter.test.ts by vite.config.ts, whose helpers it uses: turns as
// today's agy sends them, for what that file does not cover.
describe("scenarios", () => {
  type Step =
    | Record<string, unknown>
    | { readonly wait: number }
    | { readonly ask: Record<string, unknown> }
    | { readonly form: Record<string, unknown> };
  interface Scenario {
    readonly mode?: RuntimeMode;
    readonly interaction?: "default" | "plan";
    readonly text?: string;
    /** What each prompt sends before it is answered. */
    readonly prompts: ReadonlyArray<ReadonlyArray<Step>>;
    readonly ends?: ReadonlyArray<unknown>;
    readonly answers?: ReadonlyArray<Record<string, unknown>>;
    readonly init?: Partial<EffectAcpSchema.InitializeResponse>;
    readonly runtime?: FakeAcpRuntimeOptions;
    readonly policy?: Partial<ProviderAdapter.ProviderAdapterRuntimePolicy>;
    readonly selection?: ModelSelection;
    /** Instead of waiting for the answers and the end. */
    readonly act?: (agy: any, turn: any) => Effect.Effect<any, any, any>;
  }

  const allow = [
    { optionId: "always", name: "Allow always", kind: "allow_always" },
    { optionId: "once", name: "Allow", kind: "allow_once" },
    { optionId: "no", name: "Deny", kind: "reject_once" },
  ];
  const text = (value: string, messageId?: string) => ({
    sessionUpdate: "agent_message_chunk",
    content: { type: "text", text: value },
    ...(messageId === undefined ? {} : { messageId }),
  });
  const thought = (value: string, messageId?: string) => ({
    sessionUpdate: "agent_thought_chunk",
    content: { type: "text", text: value },
    ...(messageId === undefined ? {} : { messageId }),
  });
  const call = (toolCallId: string, title: string, kind: string, rest: object = {}) => ({
    sessionUpdate: "tool_call",
    toolCallId,
    title,
    kind,
    status: "in_progress",
    ...rest,
  });
  const done = (toolCallId: string, rest: object = {}) => ({
    sessionUpdate: "tool_call_update",
    toolCallId,
    status: "completed",
    ...rest,
  });
  const said = (value: string) => ({ type: "content", content: { type: "text", text: value } });
  const command = (id: string, line: string, input: object = {}) =>
    call(id, line, "execute", { rawInput: { CommandLine: line, Cwd: "/workspace", ...input } });
  const permission = (toolCall: Record<string, unknown>, rest: object = {}) => ({
    ask: { sessionId: SESSION_ID, toolCall, options: allow, ...rest },
  });

  const run = (name: string, scenario: Scenario) =>
    it.effect(name, () =>
      Effect.gen(function* () {
        let count = 0;
        const agy = yield* openAgyHarness({
          agentVersion: "1.6.3",
          runtimeMode: scenario.mode ?? "full-access",
          interactionMode: scenario.interaction ?? "default",
          ...(scenario.policy === undefined ? {} : { runtimePolicy: scenario.policy }),
          ...(scenario.selection === undefined ? {} : { modelSelection: scenario.selection }),
          cwd: "/workspace",
          runtime: {
            ...(scenario.init === undefined
              ? {}
              : { initializeResult: agyInit("1.6.3", scenario.init) }),
            onPrompt: Effect.fn("scenarios.onPrompt")(function* (_payload, _options, ctrl) {
              const at = count++;
              for (const step of scenario.prompts[at] ?? []) {
                if ("wait" in step) yield* Effect.sleep(step.wait as number);
                else if ("ask" in step) yield* ctrl.requestPermission(step.ask as any);
                else if ("form" in step) yield* ctrl.requestElicitation(step.form as any);
                else {
                  yield* ctrl.emitSessionUpdate(
                    normalizeAntigravitySessionUpdate({
                      sessionId: SESSION_ID,
                      update: step as any,
                    }).update,
                  );
                }
              }
              const end = scenario.ends?.[at] ?? END_TURN;
              if (end === "never") return yield* Effect.never;
              if (end instanceof EffectAcpErrors.AcpRequestError) return yield* end;
              return end as EffectAcpSchema.PromptResponse;
            }),
            ...scenario.runtime,
          },
        });
        const turn = yield* agy.thread.startTurn(scenario.text ?? "Go on");
        if (scenario.act !== undefined) {
          yield* scenario.act(agy, turn);
        } else {
          // Answering emits no event, so an answered request still looks open.
          const answered = new Set<string>();
          for (const answer of scenario.answers ?? []) {
            yield* TestClock.adjust("1 second");
            const request = yield* turn.awaitRequest((asked) => !answered.has(asked.id));
            answered.add(request.id);
            yield* turn.respond({ requestId: request.id, ...answer } as any);
          }
          yield* TestClock.adjust("10 seconds");
          yield* turn.awaitTerminal();
        }
        yield* TestClock.adjust("5 minutes");
      }).pipe(Effect.provide(layerSession)) as any,
    );

  // Text

  run("messages with ids, thoughts and a command between them", {
    prompts: [
      [
        thought("First I look", "t1"),
        thought(" at the file.", "t1"),
        text("I will check ", "m1"),
        { wait: 100 },
        text("the file.", "m1"),
        { wait: 100 },
        command("c1", "cat a.txt"),
        done("c1", { rawOutput: { output: "one\ntwo", exit_code: 0 } }),
        thought("Good.", "t2"),
        text("It has ", "m2"),
        { wait: 100 },
        text("two lines.", "m2"),
        { sessionUpdate: "usage_update", used: 1200, size: 100000 },
      ],
    ],
    ends: [
      {
        stopReason: "end_turn",
        usage: { totalTokens: 90, inputTokens: 60, outputTokens: 20, thoughtTokens: 10 },
      },
    ],
  });

  run("an unfinished code block stays open around a tool", {
    prompts: [
      [
        text("Look:\n```ts\nconst a"),
        call("r1", "Run view_file", "read", { rawInput: { AbsolutePath: "/workspace/a.ts" } }),
        done("r1", { content: [said("const a = 1;")] }),
        text(" = 1;\n```\nDone."),
        AGY_USAGE,
      ],
    ],
  });

  run("blank text and other content", {
    prompts: [
      [
        text("\n"),
        text(""),
        { sessionUpdate: "agent_message_chunk", content: { type: "image", mimeType: "image/png" } },
        {
          sessionUpdate: "agent_message_chunk",
          content: { type: "resource_link", name: "notes", uri: "file:///workspace/notes.md" },
        },
        text("End."),
        AGY_USAGE,
      ],
    ],
  });

  // Tools

  run("commands: output, exit code, failure, output in parts", {
    prompts: [
      [
        command("c1", "git status --short"),
        { sessionUpdate: "tool_call_update", toolCallId: "c1", content: [said(" M a.txt")] },
        done("c1", { rawOutput: { output: " M a.txt\n", exit_code: 0 } }),
        command("c2", "false"),
        done("c2", { rawOutput: { output: "", exit_code: 1 } }),
        command("c3", "missing"),
        {
          sessionUpdate: "tool_call_update",
          toolCallId: "c3",
          status: "failed",
          content: [said("command not found: missing")],
        },
        call("c4", "Run command", "execute", { status: "pending" }),
        {
          sessionUpdate: "tool_call_update",
          toolCallId: "c4",
          status: "in_progress",
          rawInput: { CommandLine: "echo later" },
        },
        done("c4", { content: [said("later")] }),
        AGY_USAGE,
      ],
    ],
  });

  run("files: read, list, search, find", {
    prompts: [
      [
        call("r1", "Run view_file", "read", {
          rawInput: { AbsolutePath: "/workspace/src/a.ts", StartLine: 1, EndLine: 20 },
          locations: [{ path: "/workspace/src/a.ts", line: 1 }],
        }),
        done("r1", { content: [said("const a = 1;")] }),
        call("r2", "Running client_view_file", "read", {
          rawInput: { AbsolutePath: "/workspace/logo.png" },
        }),
        done("r2", { content: [] }),
        call("l1", "Run list_dir", "other", { rawInput: { DirectoryPath: "/workspace" } }),
        done("l1", { content: [said("a.ts\nb.ts")] }),
        call("s1", "Run grep_search", "search", {
          rawInput: { SearchPath: "/workspace", Query: "const" },
        }),
        done("s1", {
          content: [said("/workspace/src/a.ts:1:const a = 1;\n/workspace/src/b.ts:4:const b = 2;")],
        }),
        call("s2", "Run find_by_name", "search", {
          rawInput: { SearchDirectory: "/workspace", Pattern: "*.ts" },
        }),
        done("s2", { content: [said("src/a.ts\nsrc/b.ts")] }),
        AGY_USAGE,
      ],
    ],
  });

  run("files: edit, create, delete, move", {
    prompts: [
      [
        call("e1", "Run edit_file", "edit", {
          rawInput: { TargetFile: "/workspace/a.txt" },
          locations: [{ path: "/workspace/a.txt" }],
          content: [
            { type: "diff", path: "/workspace/a.txt", oldText: "one\ntwo\n", newText: "one\n2\n" },
          ],
        }),
        done("e1"),
        call("e2", "Run write_to_file", "edit", {
          rawInput: { TargetFile: "/workspace/new.txt", CodeContent: "hello\n" },
        }),
        done("e2", {
          content: [{ type: "diff", path: "/workspace/new.txt", oldText: null, newText: "hello\n" }],
        }),
        call("e3", "Edit files", "edit"),
        done("e3", {
          content: [
            { type: "diff", path: "/workspace/x.txt", oldText: "x\n", newText: "y\n" },
            { type: "diff", path: "/workspace/z.txt", oldText: "z\n", newText: "" },
          ],
        }),
        call("e4", "Run edit_file", "edit", { rawInput: { TargetFile: "/workspace/a.txt" } }),
        {
          sessionUpdate: "tool_call_update",
          toolCallId: "e4",
          status: "failed",
          content: [said("target content not found")],
        },
        call("d1", "Delete old.txt", "delete", { locations: [{ path: "/workspace/old.txt" }] }),
        done("d1"),
        call("m1", "Move b.txt", "move", { locations: [{ path: "/workspace/b.txt" }] }),
        done("m1"),
        AGY_USAGE,
      ],
    ],
  });

  run("web, thinking, other and MCP tools", {
    prompts: [
      [
        call("w1", "Run search_web", "search", { rawInput: { query: "rust tokio" } }),
        done("w1", { content: [said("Tokio is a runtime.")] }),
        call("w2", "Run read_url_content", "fetch", { rawInput: { Url: "https://tokio.rs" } }),
        done("w2", { content: [said("Tokio")] }),
        call("t1", "Think", "think"),
        done("t1", { content: [said("Hm.")] }),
        call("o1", "Run wait", "other", { rawInput: { Seconds: 1 } }),
        done("o1", { rawOutput: { ok: true } }),
        call("p1", "Run mcp_docs_lookup", "other", { rawInput: { name: "tokio" } }),
        done("p1", { content: [said("found")] }),
        call("p2", "Run mcp_t3-code_t3_thread_read", "other", { rawInput: { threadId: "t" } }),
        done("p2", { content: [said('{"messages":[]}')] }),
        call("p3", "MCP Tool tool_call", "execute", {
          rawInput: {
            ServerName: "t3-code",
            ToolName: "tool_call",
            Arguments: { name: "t3_thread_list", arguments: { limit: 3 } },
          },
        }),
        done("p3", { rawOutput: { output: '{"threads":[]}' } }),
        call("p4", "Run mcp_docs_lookup", "other", { rawInput: { name: "gone" } }),
        {
          sessionUpdate: "tool_call_update",
          toolCallId: "p4",
          status: "failed",
          rawOutput: { error: "not found" },
        },
        AGY_USAGE,
      ],
    ],
  });

  run("a subagent and what it does", {
    prompts: [
      [
        call("a1", "Run invoke_subagent", "other", {
          rawInput: { TypeName: "research", Role: "Reader", Prompt: "Read it" },
        }),
        text("I wait."),
        AGY_USAGE,
        done("a1", { rawOutput: { output: "It says hello." } }),
        text("It says hello."),
        AGY_USAGE,
      ],
    ],
  });

  // Requests

  run("approvals: once, for the chat, denied", {
    mode: "approval-required",
    prompts: [
      [
        command("c1", "rm a.txt"),
        permission({ toolCallId: "c1", title: "Run command", kind: "execute" }),
        done("c1", { rawOutput: { output: "", exit_code: 0 } }),
        permission({
          toolCallId: "c2",
          title: "Run write_to_file?",
          kind: "edit",
          rawInput: { TargetFile: "/workspace/b.txt", CodeContent: "b" },
        }),
        permission({
          toolCallId: "c3",
          title: "Run view_file?",
          kind: "read",
          rawInput: { AbsolutePath: "/elsewhere/c.txt" },
        }),
        permission({
          toolCallId: "c4",
          title: "Run read_url_content?",
          kind: "fetch",
          rawInput: { Url: "https://example.com" },
        }),
        text("Done."),
        AGY_USAGE,
      ],
    ],
    answers: [
      { decision: "accept" },
      { decision: "acceptForSession" },
      { decision: "decline" },
    ],
  });

  run("approvals the chat's mode answers", {
    mode: "auto-accept-edits",
    prompts: [
      [
        permission({
          toolCallId: "e1",
          title: "Run write_to_file?",
          kind: "edit",
          rawInput: { TargetFile: "/workspace/b.txt", CodeContent: "b" },
          locations: [{ path: "/workspace/b.txt" }],
        }),
        permission({
          toolCallId: "r1",
          title: "Run view_file?",
          kind: "read",
          rawInput: { AbsolutePath: "/workspace/c.txt" },
        }),
        permission({
          toolCallId: "p1",
          title: "Run mcp_t3-code_t3_thread_read?",
          kind: "other",
          rawInput: {},
        }),
        text("Done."),
        AGY_USAGE,
      ],
    ],
  });

  run("a question asked as a permission", {
    prompts: [
      [
        text("One question."),
        {
          ask: {
            sessionId: SESSION_ID,
            toolCall: {
              toolCallId: "interaction_12",
              title: "Which result label should be used?",
              rawInput: {},
            },
            options: [
              { optionId: "1", name: "Verified", kind: "allow_once" },
              { optionId: "2", name: "Needs review", kind: "allow_once" },
            ],
          },
        },
        text("Thanks."),
        AGY_USAGE,
      ],
    ],
    act: Effect.fn("question")(function* (_agy: any, turn: any) {
      const request = yield* turn.awaitRequest();
      const id = request.questions?.[0]?.id ?? request.payload?.questions?.[0]?.id;
      yield* turn.respond({
        requestId: request.id,
        decision: "accept",
        answers: { [id ?? "interaction_12"]: "Needs review" },
      });
      yield* TestClock.adjust("10 seconds");
      yield* turn.awaitTerminal();
    }),
  });

  const form = {
    sessionId: SESSION_ID,
    mode: "form",
    message: "Please choose.",
    requestedSchema: {
      type: "object",
      properties: {
        q1: {
          type: "string",
          title: "Which deploy target should we use?",
          oneOf: [
            { const: "1", title: "staging" },
            { const: "2", title: "production" },
          ],
        },
        q2: {
          type: "array",
          title: "Which stages should run?",
          items: {
            anyOf: [
              { const: "1", title: "Type checking" },
              { const: "2", title: "Unit tests" },
            ],
          },
        },
      },
      required: ["q1"],
    },
  };

  run("a form: answered, dismissed and one that cannot be shown", {
    prompts: [
      [
        { form },
        { form },
        { form },
        { form: { sessionId: SESSION_ID, mode: "url", url: "https://example.com", message: "Go" } },
        text("Thanks."),
        AGY_USAGE,
      ],
    ],
    answers: [
      { decision: "accept", answers: { q1: "2", q2: ["2"] } },
      // Not a value the form offers.
      { decision: "accept", answers: { q1: "production", q2: ["Unit tests"] } },
      { decision: "cancel", answers: null },
    ],
  });

  run("Stop withdraws what the agent asked", {
    mode: "approval-required",
    prompts: [
      [
        command("c1", "rm a.txt"),
        permission({ toolCallId: "c1", title: "Run command", kind: "execute" }),
      ],
      [text("Again."), AGY_USAGE],
    ],
    act: Effect.fn("stop")(function* (agy: any, turn: any) {
      yield* turn.awaitRequest();
      yield* TestClock.adjust("1 second");
      const stopping = yield* turn.interrupt().pipe(Effect.forkScoped);
      // The adapter waits 2 s for the open request to be answered.
      yield* TestClock.adjust("3 seconds");
      yield* Fiber.join(stopping);
      yield* turn.awaitTerminal();
      yield* agy.thread.turn("Next");
    }),
  });

  // Plans, notices, compaction

  run("plans with and without an id", {
    prompts: [
      [
        {
          sessionUpdate: "plan",
          entries: [
            { content: "Read", priority: "medium", status: "in_progress" },
            { content: "Write", priority: "medium", status: "pending" },
          ],
        },
        text("Reading."),
        {
          sessionUpdate: "plan",
          entries: [
            { content: "Read", priority: "medium", status: "completed" },
            { content: "Write", priority: "medium", status: "in_progress" },
          ],
        },
        {
          sessionUpdate: "plan_update",
          plan: { type: "markdown", planId: "p1", content: "# Plan\n\n1. Do it" },
        },
        {
          sessionUpdate: "plan_update",
          plan: {
            type: "items",
            planId: "p2",
            entries: [{ content: "Only", priority: "low", status: "pending" }],
          },
        },
        AGY_USAGE,
      ],
      [{ sessionUpdate: "plan_removed", planId: "p2" }, text("Gone."), AGY_USAGE],
    ],
    act: Effect.fn("plans")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.thread.turn("Remove it");
    }),
  });

  run("notices and an update nobody knows", {
    prompts: [
      [
        text("Start "),
        { sessionUpdate: "notice", title: "Slow network", severity: "warning" },
        {
          sessionUpdate: "notice",
          title: "Stopped",
          description: "The quota is used up.",
          severity: "error",
        },
        { sessionUpdate: "something_new", value: 1 },
        text("and end."),
        AGY_USAGE,
      ],
    ],
  });

  run("a compaction the agent does by itself", {
    prompts: [
      [
        { sessionUpdate: "usage_update", used: 90000, size: 100000 },
        { sessionUpdate: "compaction_update", compactionId: "k1", status: "in_progress" },
        {
          sessionUpdate: "compaction_summary_chunk",
          compactionId: "k1",
          content: { type: "text", text: "We talked." },
        },
        { sessionUpdate: "compaction_update", compactionId: "k1", status: "completed" },
        text("On we go."),
        { sessionUpdate: "usage_update", used: 4000, size: 100000 },
      ],
      [text("Second."), AGY_USAGE],
    ],
    act: Effect.fn("compaction")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.thread.turn("Next");
    }),
  });

  run("a title and usage between turns", {
    prompts: [[text("One."), AGY_USAGE]],
    act: Effect.fn("title")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.send({ sessionUpdate: "session_info_update", title: "A title" });
      yield* agy.send({ sessionUpdate: "usage_update", used: 9100, size: 1048576 });
    }),
  });

  // How a turn ends

  for (const stopReason of ["refusal", "max_tokens", "max_turn_requests"] as const) {
    run(`the agent stops with ${stopReason}`, {
      prompts: [[command("c1", "sleep 9"), text("I cannot.")]],
      ends: [{ stopReason }],
    });
  }

  run("the agent cancels by itself", {
    prompts: [[call("r1", "Run view_file", "read"), text("Hm.")]],
    ends: [{ stopReason: "cancelled" }],
  });

  run("the prompt fails", {
    prompts: [
      [call("c0", "Run command", "execute", { status: "pending" }), command("c1", "sleep 9")],
      [text("Again."), AGY_USAGE],
    ],
    ends: [acpRequestError({ code: -32603, message: "secret internals" })],
    act: Effect.fn("fails")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.thread.turn("Next");
    }),
  });

  run("the agent is signed out", {
    prompts: [[text("Hm.")]],
    ends: [acpRequestError({ code: -32000, message: "Authentication required" })],
  });

  run("the agent's process ends in a turn", {
    prompts: [[command("c1", "sleep 9"), text("Hm.")], [text("Back."), AGY_USAGE]],
    ends: ["never"],
    act: Effect.fn("exit")(function* (agy: any, turn: any) {
      yield* agy.harness.awaitEventOf(
        "turn_item.updated",
        (e: any) => e.turnItem.nativeItemRef?.nativeId === "c1",
      );
      yield* TestClock.adjust("1 second");
      yield* agy.controller().terminate(
        new EffectAcpErrors.AcpProcessExitedError({ code: 3 } as any),
      );
      yield* turn.awaitTerminal();
      yield* agy.thread.turn("Next");
    }),
  });

  run("Stop, then the next turn", {
    prompts: [[command("c1", "sleep 9"), text("Working"), { wait: 60_000 }], [text("Yes."), AGY_USAGE]],
    act: Effect.fn("stop")(function* (agy: any, turn: any) {
      yield* TestClock.adjust("1 second");
      yield* turn.interrupt();
      yield* turn.awaitTerminal();
      yield* agy.thread.turn("Next");
    }),
  });

  run("Stop with a restart, then the next turn", {
    prompts: [[command("c1", "sleep 9"), text("Working"), { wait: 60_000 }], [text("Yes."), AGY_USAGE]],
    act: Effect.fn("restart")(function* (agy: any, turn: any) {
      yield* TestClock.adjust("1 second");
      yield* turn.interrupt({ requestRuntimeRestart: true });
      yield* turn.awaitTerminal();
      yield* agy.thread.turn("Next");
    }),
  });

  // What comes after a turn

  run("the agent goes on by itself after a turn", {
    prompts: [[text("Started."), AGY_USAGE]],
    act: Effect.fn("late")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* TestClock.adjust("1 minute");
      yield* agy.send(command("c1", "make"));
      yield* agy.send(done("c1", { rawOutput: { output: "ok", exit_code: 0 } }));
      yield* agy.send(text("The build is done."));
      yield* agy.send(AGY_USAGE);
      yield* Queue.take(agy.offered);
      const next = yield* agy.thread.startTurn("", agy.continuation);
      yield* agy.send(text("Bye."));
      yield* agy.send(AGY_USAGE);
      yield* TestClock.adjust("10 seconds");
      yield* next.awaitTerminal();
    }),
  });

  run("the user writes before the agent's late reply is shown", {
    prompts: [[text("Started."), AGY_USAGE], [text("Sure."), AGY_USAGE]],
    act: Effect.fn("late")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.send(text("The build is done."));
      yield* agy.send(AGY_USAGE);
      yield* Queue.take(agy.offered);
      yield* agy.thread.turn("And now?");
      const next = yield* agy.thread.startTurn("", agy.continuation);
      yield* TestClock.adjust("10 seconds");
      yield* next.awaitTerminal();
    }),
  });

  run("a background command keeps the turn open", {
    prompts: [[command("c1", "make", { WaitMsBeforeAsync: 500 }), text("It runs."), AGY_USAGE]],
    act: Effect.fn("background")(function* (agy: any, turn: any) {
      yield* TestClock.adjust("10 minutes");
      yield* agy.send(done("c1", { rawOutput: { output: "ok", exit_code: 0 } }));
      yield* agy.send(text("It is built."));
      yield* agy.send(AGY_USAGE);
      yield* TestClock.adjust("10 seconds");
      yield* turn.awaitTerminal();
    }),
  });

  // Steering

  run("a message during the reply waits for its end", {
    prompts: [
      [text("Counting: one, "), { wait: 2_000 }, text("two."), AGY_USAGE],
      [{ wait: 3_000 }, text("Three it is."), AGY_USAGE],
    ],
    act: Effect.fn("steer")(function* (_agy: any, turn: any) {
      yield* TestClock.adjust("1 second");
      yield* turn.steer("Go to three");
      yield* TestClock.adjust("10 seconds");
      yield* turn.awaitTerminal();
    }),
  });

  run("a message during a command", {
    prompts: [
      [command("c1", "sleep 2"), { wait: 2_000 }, done("c1"), text("Slept."), AGY_USAGE],
      [{ wait: 3_000 }, text("Fine."), AGY_USAGE],
    ],
    act: Effect.fn("steer")(function* (_agy: any, turn: any) {
      yield* TestClock.adjust("1 second");
      yield* turn.steer("Hurry");
      yield* TestClock.adjust("10 seconds");
      yield* turn.awaitTerminal();
    }),
  });

  run("a message while the agent waits for an answer", {
    mode: "approval-required",
    prompts: [
      [
        command("c1", "rm a.txt"),
        permission({ toolCallId: "c1", title: "Run command", kind: "execute" }),
        done("c1", { rawOutput: { output: "", exit_code: 0 } }),
        text("Done."),
        AGY_USAGE,
      ],
    ],
    act: Effect.fn("steer")(function* (_agy: any, turn: any) {
      const request = yield* turn.awaitRequest();
      yield* Effect.exit(turn.steer("Hurry"));
      yield* turn.respond({ requestId: request.id, decision: "accept" });
      yield* TestClock.adjust("10 seconds");
      yield* turn.awaitTerminal();
    }),
  });

  run("a message the agent refuses", {
    prompts: [[text("Counting"), { wait: 5_000 }, text("."), AGY_USAGE], []],
    ends: [undefined, acpRequestError({ code: -32603, message: "busy" })],
    act: Effect.fn("steer")(function* (_agy: any, turn: any) {
      yield* TestClock.adjust("1 second");
      yield* turn.steer("Go on");
      yield* TestClock.adjust("20 seconds");
      yield* turn.awaitTerminal();
    }),
  });

  // The session

  run("slash commands go out alone", {
    text: "/usage",
    prompts: [[text("5h: 20%"), AGY_USAGE]],
  });

  run("a compaction the user asks for", {
    prompts: [[text("One."), AGY_USAGE], [], [text("Two."), AGY_USAGE]],
    act: Effect.fn("compact")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.controller().emitAvailableCommands([{ name: "compact", description: "" }]);
      const compact = yield* agy.thread.compact("/compact");
      yield* compact.awaitTerminal();
      yield* agy.thread.turn("Next");
    }),
  });

  run("another model and mode in the next turn", {
    prompts: [[text("One."), AGY_USAGE], [text("Two."), AGY_USAGE], [text("Three."), AGY_USAGE]],
    act: Effect.fn("model")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.thread.turn("Next", {
        modelSelection: { instanceId: agy.instanceId, model: "gemini-test-high" },
        runtimePolicy: { runtimeMode: "approval-required" },
      });
      yield* Effect.exit(
        agy.thread.turn("Next", {
          modelSelection: { instanceId: agy.instanceId, model: "no-such-model" },
        }),
      );
    }),
  });

  run("back to the start of the chat", {
    prompts: [[text("One."), AGY_USAGE], [text("Two."), AGY_USAGE]],
    act: Effect.fn("rollback")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.thread.rollback();
      yield* agy.thread.turn("Again");
    }),
  });

  run("a copy of the chat", {
    init: {
      agentCapabilities: {
        loadSession: true,
        sessionCapabilities: { resume: {}, fork: {}, close: {} },
        promptCapabilities: { image: true, audio: false, embeddedContext: true },
      },
    } as any,
    prompts: [[text("One."), AGY_USAGE]],
    act: Effect.fn("fork")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      yield* agy.thread.fork();
    }),
  });

  run("notes for the agent are sent once", {
    prompts: [[text("One."), AGY_USAGE], [text("Two."), AGY_USAGE]],
    act: Effect.fn("notes")(function* (agy: any, turn: any) {
      yield* turn.awaitTerminal();
      const appContext = [
        { key: "app-1", text: "The widget shows 3.", updatedAt: "2026-12-24T00:00:00.000Z" },
      ];
      yield* agy.thread.turn("Next", { appContext });
      yield* agy.thread.turn("Next", { appContext });
    }),
  });
});
