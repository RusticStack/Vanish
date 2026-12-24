// Runs the browser tools of the TypeScript server on the invented pages of scenarios.json, in the
// pinned browser, and writes what they answered.
import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import { it } from "@effect/vitest";
import { EnvironmentId, ProviderInstanceId, ThreadId } from "@t3tools/contracts";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Stream from "effect/Stream";
import { McpSchema, McpServer } from "effect/ai";

import * as ServerConfig from "@server/config.ts";
import * as ServerEnvironment from "@server/environment/ServerEnvironment.ts";
import * as McpHttpServer from "@server/mcp/McpHttpServer.ts";
import * as McpInvocationContext from "@server/mcp/McpInvocationContext.ts";
import * as McpToolAccessTestkit from "@server/mcp/McpToolAccess.testkit.ts";
import * as PreviewAutomationBroker from "@server/mcp/PreviewAutomationBroker.ts";
import * as DesktopBrowserChannel from "@server/preview/DesktopBrowserChannel.ts";
import * as Manager from "@server/preview/Manager.ts";
import * as PreviewAgentActivity from "@server/preview/PreviewAgentActivity.ts";
import * as PreviewBrowser from "@server/preview/PreviewBrowser.ts";
import * as ServerBrowser from "@server/preview/ServerBrowser.ts";

const fs = process.getBuiltinModule("node:fs");
const path = process.getBuiltinModule("node:path");
const http = process.getBuiltinModule("node:http");
const executable = process.env.VANISH_TEST_BROWSER!;
const { pages, scenarios } = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, "scenarios.json"), "utf8"));
const only = process.env.VANISH_ONLY?.split(",");

const environmentId = EnvironmentId.make("environment-1");
const scope = {
  environmentId,
  requestNamespace: "session-1",
  thread: { threadId: ThreadId.make("thread-1"), providerSessionId: "session-1", providerInstanceId: ProviderInstanceId.make("codex") },
  client: undefined,
  capabilities: new Set(["preview"] as const),
  issuedAt: 1,
};
const client = McpSchema.McpServerClient.of({
  clientId: 1,
  clientCapabilities: {},
  clientInfo: { name: "recorder", version: "1.0.0" },
  protocolVersion: "2025-06-18",
  initializePayload: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "recorder", version: "1.0.0" } },
  getClient: Effect.die("unused"),
});
const layer = McpHttpServer.layerPreviewToolkit.pipe(
  Layer.provideMerge(McpHttpServer.layerInProcessMcpServer),
  Layer.provideMerge(McpToolAccessTestkit.liveThreadsLayer),
  Layer.provideMerge(ServerBrowser.layer),
  Layer.provideMerge(
    Layer.mergeAll(
      PreviewAutomationBroker.layer,
      Manager.layer,
      PreviewAgentActivity.layer,
      Layer.succeed(ServerEnvironment.ServerEnvironment, { getEnvironmentId: Effect.succeed(environmentId), getDescriptor: Effect.die("unused") } as any),
      Layer.succeed(PreviewBrowser.PreviewBrowser, { executable: Effect.succeed(executable), installed: Effect.succeed(Option.some(executable)) } as any),
      Layer.succeed(DesktopBrowserChannel.DesktopBrowserChannel, {
        available: false,
        awaitAttached: () => Effect.succeed(false),
        detached: Stream.never,
        attached: Stream.never,
        isAttached: () => Effect.succeed(false),
        isShown: () => false,
        isRecording: () => false,
        awaitShown: () => Effect.succeed(false),
        loadFailure: () => undefined,
        endpoint: () => Effect.die("unused"),
        pointer: () => Effect.void,
        viewerSize: () => Effect.void,
        turn: () => Effect.void,
      } as any),
    ),
  ),
  Layer.provideMerge(ServerConfig.layerTest(process.cwd(), { prefix: "vanish-record-" })),
  Layer.provideMerge(Layer.mergeAll(NodeServices.layer, NodeCrypto.layer)),
);

const serve = Effect.acquireRelease(
  Effect.promise(
    () =>
      new Promise<any>((done) => {
        const server = http.createServer((request, response) => {
          const page = pages[request.url!.split("?")[0]!] ?? { status: 404, body: "nothing here" };
          const { status = 200, type = "text/html; charset=utf-8", headers = {}, body } = typeof page === "string" ? { body: page } as any : page;
          response.writeHead(status, { "content-type": type, ...headers });
          response.end(body.replaceAll("{port}", String((server.address() as any).port)));
        });
        server.listen(0, "127.0.0.1", () => done(server));
      }),
  ),
  (server) => Effect.sync(() => server.closeAllConnections() ?? server.close()),
);

const out: any[] = [];
for (const scenario of scenarios) {
  if (only && !only.includes(scenario.name)) continue;
  it.live(
    scenario.name,
    () =>
      Effect.scoped(
        Effect.gen(function* () {
          const server = yield* serve;
          const port = String((server.address() as any).port);
          const mcp = yield* McpServer.McpServer;
          const steps: any[] = [];
          let tab = "";
          let tree = "";
          const ref = (_: string, nth: string, name: string) =>
            [...tree.matchAll(new RegExp(`"${name}".*? \\[ref=([^\\]]+)\\]`, "g"))][Number(nth) - 1]![1]!;
          for (const step of scenario.steps) {
            const input = JSON.parse(JSON.stringify(step.input ?? {}).replaceAll("{site}", `127.0.0.1:${port}`).replaceAll('"{port}"', port).replaceAll("{port}", port).replaceAll("{tab}", tab).replace(/\{ref(\d):([^}]+)\}/g, ref));
            const answer: any = yield* mcp
              .callTool({ name: step.tool, arguments: input })
              .pipe(
                Effect.provideService(McpInvocationContext.McpInvocationContext, scope as any),
                Effect.provideService(McpSchema.McpServerClient, client),
                Effect.catchIf(
                  () => true,
                  (error: any) => Effect.succeed({ isError: true, refused: error.message, content: [] }),
                ),
              );
            if (step.tool === "preview_snapshot" && !answer.isError)
              tree = JSON.parse(answer.content[1].text).accessibilityTree;
            tab = answer.structuredContent?.tabId ?? tab;
            steps.push({
              tool: step.tool,
              input: step.input ?? {},
              isError: answer.isError === true,
              ...(answer.refused ? { refused: answer.refused } : {}),
              content: answer.content.map((part: any) => (part.type === "text" ? part.text : { type: part.type, mimeType: part.mimeType })),
              structured: answer.structuredContent ?? null,
            });
          }
          out.push({ name: scenario.name, port, steps });
        }),
      ).pipe(Effect.provide(layer)) as any,
    120_000,
  );
}

it("writes the answers", () => {
  fs.writeFileSync(process.env.VANISH_OUT!, JSON.stringify(out, null, 1));
});
