// Replays the Claude transcripts in apps/server/testkit/fixtures through the TypeScript
// ClaudeAdapter and writes what it produced, so the Rust events can be compared with it.
// Run: node --import ./tests/record/resolve-from-server.mjs tests/record/adapter.mjs [fixture...]
// It points HOME and CLAUDE_CONFIG_DIR at an empty temporary directory and never starts a CLI.
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";

const home = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "vanish-claude-record-"));
for (const key of Object.keys(process.env)) {
  if (/^(CLAUDE|ANTHROPIC|MCP_|ENABLE_)/i.test(key)) delete process.env[key];
}
process.env.HOME = home;
process.env.USERPROFILE = home;
process.env.CLAUDE_CONFIG_DIR = NodePath.join(home, ".claude");

const repo = new URL("../../../../../", import.meta.url);
const from = (path) => import(new URL(path, repo).href);
const out = new URL("../fixtures/adapter/", import.meta.url);
NodeFS.mkdirSync(out, { recursive: true });

const Effect = await import("effect/Effect");
const NodeServices = await import("@effect/platform-node/NodeServices");
const NodeCrypto = await import("@effect/platform-node/NodeCrypto");
const Layer = await import("effect/Layer");
const IdAllocator = await import("@t3tools/provider-core/server/IdAllocator");
const { checkpointWorkspace } = await import("@t3tools/provider-testing/replayWorkspace");
const { readProviderReplayTranscript } = await import("@t3tools/provider-testing/replayTranscript");
const { provideDeterministicTestRuntime } = await from("apps/server/testkit/DeterministicRuntime.ts");
const { ORCHESTRATOR_REPLAY_FIXTURES } = await from("apps/server/testkit/fixtures/index.ts");
const { materializeFixtureInput } = await from("apps/server/testkit/fixtures/shared.ts");
const Harness = await from("apps/server/testkit/ProviderReplayHarness.ts");
const { materializeReplayTranscriptRuntimeInstructions } = await from(
  "apps/server/testkit/ReplayRuntimeInstructions.ts",
);
const { ClaudeOrchestratorReplayHarness } = await from(
  "apps/server/src/orchestration-v2/Adapters/ClaudeAdapter.testkit.ts",
);

const wanted = new Set(process.argv.slice(2));

const run = (fixture, driver) =>
  Effect.gen(function* () {
    const recorded = yield* readProviderReplayTranscript(driver.transcriptFile).pipe(
      Effect.provide(NodeServices.layer),
    );
    const through = driver.transcriptEntriesThroughLabel;
    const end = through === undefined ? -1 : recorded.entries.findIndex((entry) => entry.label === through);
    const raw = end === -1 ? recorded : { ...recorded, entries: recorded.entries.slice(0, end + 1) };
    const replay = materializeReplayTranscriptRuntimeInstructions(raw, {
      driver: driver.driver,
      model: driver.modelSelection.model,
    });
    const fixtureInput = fixture.buildInput();
    const workspace = yield* checkpointWorkspace(fixture.name, fixtureInput.workspaceFiles);
    const harness = ClaudeOrchestratorReplayHarness;
    const transcript = yield* harness.decodeTranscript(replay);
    const materialized = yield* materializeFixtureInput({
      scenario: fixture.name,
      fixtureInput,
      driver: driver.driver,
      modelSelection: driver.modelSelection,
    }).pipe(Effect.provide(IdAllocator.layer), provideDeterministicTestRuntime);
    return yield* Harness.runOrchestratorV2ProviderReplayScenario(
      {
        name: `${fixture.name}/${driver.driver}`,
        transcript,
        commands: materialized.commands,
        steps: materialized.steps,
        projectionThreadIds: materialized.projectionThreadIds,
        runtimePolicyOverride: { ...driver.runtimePolicyOverride, cwd: workspace },
      },
      harness,
      { settings: Harness.enabledInstanceSettings(driver) },
    ).pipe(provideDeterministicTestRuntime);
  }).pipe(Effect.scoped);

// Only what a provider produces is kept: ids, times and orchestration bookkeeping are dropped.
const DROPPED = new Set([
  "id", "threadId", "runId", "nodeId", "providerThreadId", "providerTurnId", "nativeItemRef",
  "parentItemId", "ordinal", "startedAt", "completedAt", "updatedAt", "createdAt", "messageId",
  "requestId", "attemptId", "checkpointScopeId", "subagentId", "childThreadId", "nativeThreadRef",
]);
const strip = (value) =>
  Array.isArray(value)
    ? value.map(strip)
    : value !== null && typeof value === "object"
      ? Object.fromEntries(
          Object.entries(value)
            .filter(([key]) => !DROPPED.has(key))
            .map(([key, entry]) => [key, strip(entry)]),
        )
      : value;

const failed = [];
for (const fixture of ORCHESTRATOR_REPLAY_FIXTURES) {
  if (wanted.size > 0 && !wanted.has(fixture.name)) continue;
  for (const driver of fixture.providers) {
    if (driver.driver !== "claudeAgent") continue;
    try {
      const result = await Effect.runPromise(
        run(fixture, driver).pipe(Effect.provide(Layer.merge(NodeServices.layer, NodeCrypto.layer))),
      );
      const threads = [...result.projections.values()].map((projection) => ({
        subagent: projection.thread.lineage.parentThreadId !== null,
        runs: projection.runs.map((entry) => entry.status),
        // Git checkpoints and the user's own messages are the orchestrator's, not the provider's.
        items: projection.turnItems
          .filter((item) => item.type !== "checkpoint" && item.type !== "user_message")
          .map(strip),
      }));
      NodeFS.writeFileSync(
        new URL(`${fixture.name}.json`, out),
        JSON.stringify({ threads }, null, 1).replaceAll(JSON.stringify(home).slice(1, -1), "$HOME") + "\n",
      );
      console.log("ok", fixture.name);
    } catch (error) {
      failed.push(fixture.name);
      console.log("FAILED", fixture.name, String(error?.stack ?? error).slice(0, 1500));
    }
  }
}
NodeFS.rmSync(home, { recursive: true, force: true });
console.log(failed.length === 0 ? "all recorded" : `failed: ${failed.join(" ")}`);
process.exit(failed.length === 0 ? 0 : 1);
