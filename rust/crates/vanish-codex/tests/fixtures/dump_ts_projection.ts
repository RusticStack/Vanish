// Writes what the TypeScript Codex adapter produces for every recorded Codex transcript.
// Not part of the Rust build. To regenerate, copy this file to
// apps/server/replays/zz_vanish_dump.test.ts, run from the repository root
//   VANISH_DUMP_DIR=<crate>/tests/fixtures/ts vp test run apps/server/replays/zz_vanish_dump.test.ts
// with HOME/USERPROFILE/CODEX_HOME pointing at an empty directory, and delete the copy.
import * as NodeFS from "node:fs";
import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import { describe } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Predicate from "effect/Predicate";

import type { ProviderReplayTranscript } from "@t3tools/contracts";
import { materializeReplayTranscriptWorkspace } from "@t3tools/provider-testing/replayTranscript";
import { CodexOrchestratorReplayHarness } from "../src/orchestration-v2/Adapters/CodexAdapter.testkit.ts";
import { itRunsReplayFixtures, runReplayFixture } from "../testkit/ProviderReplayFixtures.ts";

const OUT = process.env.VANISH_DUMP_DIR!;

const renameRecordedThread =
  (recordedScenario: string, scenario: string) =>
  (transcript: ProviderReplayTranscript): ProviderReplayTranscript => ({
    ...transcript,
    entries: transcript.entries.map((entry) =>
      entry.type === "expect_outbound" &&
      Predicate.isObject(entry.frame) &&
      entry.frame.method === "thread/name/set" &&
      Predicate.isObject(entry.frame.params) &&
      entry.frame.params.name === `Replay fixture: ${recordedScenario}`
        ? {
            ...entry,
            frame: {
              ...entry.frame,
              params: { ...entry.frame.params, name: `Replay fixture: ${scenario}` },
            },
          }
        : entry,
    ),
  });

const ITEM_KEYS = [
  "type",
  "status",
  "title",
  "text",
  "phase",
  "input",
  "output",
  "exitCode",
  "fileName",
  "diffStr",
  "changes",
  "toolName",
  "patterns",
  "steps",
  "explanation",
  "markdown",
  "requestKind",
  "prompt",
  "reason",
  "questions",
  "options",
  "appName",
  "failure",
  "retry",
  "message",
  "prompt",
  "progress",
  "result",
  "beforeTokenCount",
  "afterTokenCount",
  "toolNonExecutionKind",
] as const;

const pick = (value: Record<string, unknown>, keys: ReadonlyArray<string>) =>
  Object.fromEntries(keys.filter((key) => value[key] !== undefined).map((key) => [key, value[key]]));

describe("dump Codex projections", () => {
  itRunsReplayFixtures("codex", (input) => {
    let workspace = "";
    return runReplayFixture({
      ...input,
      driver: {
        ...input.driver,
        assertOutput: (result, transcript) => {
          const threads = [...result.projections.values()].map((projection) => ({
            nativeThreadIds: projection.providerThreads.map(
              (thread) => thread.nativeThreadRef?.nativeId ?? null,
            ),
            items: [...projection.turnItems]
              .sort((a, b) => a.ordinal - b.ordinal)
              .map((item) =>
                pick(
                  {
                    ...(item as unknown as Record<string, unknown>),
                    nativeItemId: item.nativeItemRef?.nativeId,
                    nativeThreadId:
                      projection.providerThreads.find((t) => t.id === item.providerThreadId)
                        ?.nativeThreadRef?.nativeId ?? undefined,
                  },
                  ["nativeItemId", "nativeThreadId", ...ITEM_KEYS],
                ),
              ),
            providerTurns: projection.providerTurns.map((turn) => ({
              nativeTurnId: turn.nativeTurnRef?.nativeId ?? null,
              status: turn.status,
              tokenUsage: turn.tokenUsage
                ? { ...turn.tokenUsage, updatedAt: undefined }
                : undefined,
            })),
            runs: projection.runs.map((run) => run.status),
          }));
          const json = JSON.stringify({ scenario: input.fixtureName, threads }, null, 1)
            .split(JSON.stringify(workspace).slice(1, -1))
            .join("<workspace>");
          NodeFS.mkdirSync(OUT, { recursive: true });
          NodeFS.writeFileSync(`${OUT}/${input.fixtureName}.json`, json + "\n");
          input.driver.assertOutput(result, transcript);
        },
      },
      harness: CodexOrchestratorReplayHarness,
      materializeWorkspace: (transcript, cwd) => {
        workspace = cwd;
        return Effect.succeed(materializeReplayTranscriptWorkspace(transcript, cwd));
      },
      ...(input.driver.recordedScenario === undefined
        ? {}
        : {
            transformTranscript: renameRecordedThread(
              input.driver.recordedScenario,
              input.fixtureName,
            ),
          }),
    }).pipe(Effect.provide(NodeCrypto.layerSecureRandom));
  });
});
