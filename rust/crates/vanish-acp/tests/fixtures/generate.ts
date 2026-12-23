// Writes expected.json: what the TypeScript code answers for every case in cases.json.
//
// Run from a checkout with node_modules, with a temporary copy of this file in apps/server
// (module resolution needs it there), then delete the copy:
//
//   cp rust/crates/vanish-acp/tests/fixtures/generate.ts apps/server/zz-vanish-acp-generate.ts
//   node apps/server/zz-vanish-acp-generate.ts
//   rm apps/server/zz-vanish-acp-generate.ts
//
// Only pure functions and temporary files are used: nothing starts an agent or uses a network.
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";

import * as NodeServices from "@effect/platform-node/NodeServices";
import { acpPerTurnPromptUsage } from "@t3tools/provider-acp/server/adapter";
import {
  acpContentBlockDisplayText,
  mergeToolCallState,
  parseSessionUpdateEvent,
} from "@t3tools/provider-acp/server/runtimeModel";
import { T3_MCP_TOOL_NAMES } from "@t3tools/shared/t3McpToolPresentation";
import * as Cause from "effect/Cause";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as FileSystem from "effect/FileSystem";
import * as Path from "effect/Path";

import * as Support from "./src/provider/acp/AntigravityAcpSupport.ts";
import * as ClientFiles from "./src/provider/acp/AntigravityClientFiles.ts";
import * as Protocol from "./src/provider/acp/AntigravityProtocol.ts";
import * as Auth from "./src/provider/antigravityAuthSupport.ts";

const fixtures = NodeURL.fileURLToPath(
  new URL("../../rust/crates/vanish-acp/tests/fixtures/", import.meta.url),
);
const cases = JSON.parse(NodeFS.readFileSync(NodePath.join(fixtures, "cases.json"), "utf8"));
const root = NodeFS.realpathSync(NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "vanish-acp-")));
const tool = [...T3_MCP_TOOL_NAMES][0]!;
const fill = (value: unknown) =>
  JSON.parse(
    JSON.stringify(value)
      .replaceAll("{root}", root.replaceAll("\\", "/"))
      .replaceAll("{tool}", tool),
  );
const run = <A, E>(effect: Effect.Effect<A, E, FileSystem.FileSystem | Path.Path>) =>
  Effect.runPromiseExit(effect.pipe(Effect.provide(NodeServices.layer)));
const errorText = (exit: Exit.Exit<unknown, unknown>) => {
  const error: any = Exit.isFailure(exit) ? Cause.squash(exit.cause) : undefined;
  return String(error?.errorMessage ?? error?.detail ?? error?.message);
};

const question = (q: any) => ({
  id: q.id,
  header: q.header,
  question: q.question,
  options: q.options.map((o: any) => ({
    label: o.label,
    description: o.description,
    ...(o.value === undefined ? {} : { value: o.value }),
  })),
  multiSelect: q.multiSelect === true,
  ...(q.allowCustomAnswer === undefined ? {} : { allowCustomAnswer: q.allowCustomAnswer }),
  ...(q.required === undefined ? {} : { required: q.required }),
  ...(q.minSelections === undefined ? {} : { minSelections: q.minSelections }),
});

const forms = cases.forms.map((c: any) => {
  const form = Protocol.extractAntigravityElicitationForm({
    sessionId: "session-1",
    mode: "form",
    message: c.message,
    requestedSchema: c.schema,
  } as never);
  return form === undefined
    ? null
    : {
        questions: form.questions.map(question),
        responses: c.answers.map((answers: any) => form.respond(answers)),
      };
});

const permissions = cases.permissions.map((c: any) => {
  const asked = Protocol.extractAntigravityUserInputQuestion(c.request);
  return {
    question: asked === undefined ? null : question(asked),
    selected: c.answers.map((answer: unknown) => {
      const response: any = Protocol.makeAntigravityUserInputResponse(c.request, {
        [c.request.toolCall.toolCallId]: answer,
      } as never);
      return response?.outcome.optionId ?? null;
    }),
    approvalOptions: Protocol.antigravityApprovalOptions(c.request),
  };
});

const dispositions = cases.policies.map((policy: any) =>
  fill(cases.toolCalls).map((toolCall: any) =>
    Support.antigravityPermissionDisposition(
      { ...policy, cwd: root, workspace: { extraRoots: [] } },
      { sessionId: "session-1", toolCall, options: [] } as never,
    ),
  ),
);

const modes = ["approval-required", "auto-accept-edits", "auto", "full-access"].map((mode) =>
  Support.antigravityPermissionMode(mode as never),
);

const sessionMeta = cases.sessionMeta.map(
  (c: any) => Support.antigravitySessionMeta(c.initialize, c.append, c.eager) ?? null,
);

const usage = cases.usage.map((sample: any) => {
  const turn: any = acpPerTurnPromptUsage(sample, false, "completed", true);
  return {
    inputTokens: turn.inputTokens,
    outputTokens: turn.outputTokens,
    cachedInputTokens: turn.cachedInputTokens ?? null,
    reasoningOutputTokens: turn.reasoningTokens ?? null,
  };
});

const links = await Promise.all(
  cases.login.links.map(async (link: string) =>
    Exit.isSuccess(await Effect.runPromiseExit(Auth.parseAntigravityAuthorizationUrl(link, "code"))),
  ),
);
const pending = await Effect.runPromise(
  Auth.parseAntigravityAuthorizationUrl(cases.login.link, "code"),
);
const responses = cases.login.responses.map(
  (response: string) => Auth.antigravityLoginResponse(pending, response) ?? null,
);

const updates = cases.updates.map((update: any) => {
  if (update.sessionUpdate === "agent_message_chunk") {
    return { text: acpContentBlockDisplayText(update.content) };
  }
  const [event]: any = parseSessionUpdateEvent({ sessionId: "s", update } as never).events;
  return {
    steps: event.payload.plan.map((entry: any) => ({
      text: entry.step,
      status: entry.status === "inProgress" ? "running" : entry.status,
    })),
  };
});

const toolRuns = cases.toolRuns.map((c: any) => {
  let state: any;
  for (const update of c.updates) {
    for (const event of parseSessionUpdateEvent({ sessionId: "s", update } as never).events) {
      if (event._tag === "ToolCallUpdated") state = mergeToolCallState(state, event.toolCall);
    }
  }
  const call: any = Protocol.normalizeAntigravityToolCall(state);
  return {
    kind: call.kind ?? null,
    status: call.status ?? null,
    command: call.command ?? null,
    cwd: call.data.item?.cwd ?? call.data.cwd ?? null,
    exitCode: call.data.item?.exitCode ?? null,
  };
});

const writeFiles = (dir: string, files: Record<string, string>, encoding: "utf8" | "base64") => {
  for (const [name, content] of Object.entries(files)) {
    const file = NodePath.join(dir, name);
    NodeFS.mkdirSync(NodePath.dirname(file), { recursive: true });
    NodeFS.writeFileSync(file, content, encoding);
  }
};
const workspace = NodePath.join(root, "workspace");
writeFiles(workspace, cases.files.files, "utf8");
writeFiles(workspace, cases.files.binary, "base64");
NodeFS.writeFileSync(NodePath.join(root, "outside.txt"), "secret");
const reads = [];
for (const read of cases.files.reads) {
  const requestPath = read.path.replaceAll("{root}", workspace);
  const exit = await run(
    Effect.gen(function* () {
      return yield* ClientFiles.readAntigravityClientTextFile({
        fileSystem: yield* FileSystem.FileSystem,
        path: yield* Path.Path,
        cwd: workspace,
        allowedRoots: [workspace],
        request: { ...read, path: requestPath, sessionId: "s" },
      });
    }),
  );
  reads.push(
    Exit.isSuccess(exit)
      ? { content: exit.value.content }
      : { error: errorText(exit).replaceAll(workspace, "{root}") },
  );
}

const attached = NodePath.join(root, "attached");
writeFiles(attached, cases.attachFiles, "base64");
const prefix = NodeURL.pathToFileURL(attached).href;
const attachments = [];
for (const c of cases.attachments) {
  const exit = await run(
    Support.buildAntigravityPrompt({
      input: c.text,
      attachments: c.attachments.map((a: any) => ({ ...a, id: a.name, sizeBytes: 1 })),
      resolveAttachmentPath: (a: any) => NodePath.join(attached, a.name),
      promptCapabilities: c.capabilities,
    }),
  );
  attachments.push(
    Exit.isSuccess(exit)
      ? { blocks: JSON.parse(JSON.stringify(exit.value).replaceAll(prefix, "{root}")) }
      : { error: errorText(exit) },
  );
}

NodeFS.rmSync(root, { recursive: true, force: true });
const expected = {
  tool,
  forms,
  permissions,
  dispositions,
  modes,
  sessionMeta,
  usage,
  login: { links, responses },
  updates,
  toolRuns,
  reads,
  attachments,
};
NodeFS.writeFileSync(NodePath.join(fixtures, "expected.json"), `${JSON.stringify(expected, null, 1)}\n`);
