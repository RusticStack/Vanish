// Runs tool calls against the TypeScript server over HTTP and writes what they answered and which
// commands they sent. Every scenario has its own database.
import { it } from "@effect/vitest";
import { EventId, ProjectId } from "@t3tools/contracts";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as Layer from "effect/Layer";
import { HttpBody, HttpClient, HttpRouter } from "effect/http";
import { TestClock } from "effect/testing";

import * as McpHttpServer from "@server/mcp/McpHttpServer.ts";
import * as ProjectStore from "@server/orchestration-v2/ProjectStore.ts";

import * as hooks from "./hooks.ts";
import { scenarios } from "./scenarios.ts";
import { callers, layerHttp, layerNode, seed, world } from "./world.ts";

const fs = process.getBuiltinModule("node:fs");
const path = process.getBuiltinModule("node:path");
const childProcess = process.getBuiltinModule("node:child_process");
const out = process.env.VANISH_OUT!;
const only = process.env.VANISH_ONLY?.split(",");
const START = Date.parse("2026-01-02T00:00:00.000Z");

const pause = (ms: number) => Effect.promise(() => new Promise<void>((done) => setTimeout(done, ms)));

for (const scenario of scenarios) {
  if (only !== undefined && !only.includes(scenario.name)) continue;
  it.effect(
    scenario.name,
    () => {
      const root = fs.mkdtempSync(path.join(process.env.TEMP!, "vanish-calls-"));
      const repo = path.join(root, "repo");
      fs.mkdirSync(repo);
      const git = (...args: string[]) =>
        childProcess.execFileSync("git", ["-c", "user.name=R", "-c", "user.email=r@example.com", ...args], {
          cwd: repo,
          env: { ...process.env, GIT_AUTHOR_DATE: "2026-01-01T00:00:00Z", GIT_COMMITTER_DATE: "2026-01-01T00:00:00Z" },
        });
      git("init", "-q", "-b", "main");
      fs.writeFileSync(path.join(repo, "a.txt"), "a\n");
      git("add", ".");
      git("commit", "-qm", "first");
      git("branch", "feature");
      const { registrations, layerServices, layerRegistry } = world(scenario);
      callers.clear();
      const steps: any[] = [];
      const project = (id: string, over: any = {}) => ({
        sequence: 0,
        eventId: `event:project:${id}`,
        aggregateKind: "project",
        aggregateId: id,
        occurredAt: "2026-01-01T00:00:00.000Z",
        commandId: null,
        causationEventId: null,
        correlationId: null,
        metadata: {},
        type: "project.created",
        payload: {
          projectId: id,
          title: id.replace("project:", ""),
          workspaceRoot: repo,
          defaultModelSelection: null,
          scripts: [],
          createdAt: "2026-01-01T00:00:00.000Z",
          updatedAt: "2026-01-01T00:00:00.000Z",
          ...over,
        },
      });
      const body = Effect.gen(function* () {
        if (process.env.VANISH_TRACE) console.log('built');
        yield* HttpRouter.serve(
          McpHttpServer.layerMcpTransport(registrations).pipe(Layer.provide(layerRegistry)),
          { disableListenLog: true, disableLogger: true },
        ).pipe(Layer.build);
        if (process.env.VANISH_TRACE) console.log('served');
        const http = yield* HttpClient.HttpClient;
        const store = yield* ProjectStore.ProjectStoreV2;
        const sessions = new Map<string, string>();
        let id = 0;
        let sequence = 0;
        const post = (body: any, headers: Record<string, string>) =>
          Effect.gen(function* () {
            const response = yield* http.post("/mcp", {
              headers: { accept: "application/json, text/event-stream", ...headers },
              body: HttpBody.text(typeof body === "string" ? body : JSON.stringify(body), "application/json"),
            });
            return { response, text: yield* response.text };
          });
        const session = Effect.fnUntraced(function* (as: string) {
          const known = sessions.get(as);
          if (known !== undefined) return known;
          const { response } = yield* post(
            {
              jsonrpc: "2.0",
              id: ++id,
              method: "initialize",
              params: {
                protocolVersion: "2025-06-18",
                capabilities: {},
                clientInfo: { name: "recorder", version: "1.0.0" },
              },
            },
            { authorization: `Bearer token:${as}` },
          );
          const value = response.headers["mcp-session-id"]!;
          sessions.set(as, value);
          return value;
        });
        const world = {
          root,
          repo,
          project: (projectId: string, over?: any) =>
            Effect.gen(function* () {
              const event = { ...project(projectId, over), sequence: ++sequence };
              yield* store.apply({
                ...event,
                eventId: EventId.make(event.eventId),
                aggregateId: ProjectId.make(projectId),
              } as any);
              steps.push({ k: "project", event });
            }),
          seed: (events: any[]) =>
            Effect.gen(function* () {
              const flat = events.flat();
              yield* seed(flat);
              hooks.take();
              steps.push({ k: "seed", events: flat });
            }),
          caller: (threadId: string, instance = "codex", subagent = false) =>
            Effect.sync(() => {
              callers.set(threadId, { instance, subagent });
              steps.push({ k: "caller", threadId, instance, subagent });
            }),
          /** A request as it is, for the transport itself. */
          raw: (note: string, body: any, headers: Record<string, string>) =>
            Effect.gen(function* () {
              const answer = yield* post(body, headers);
              steps.push({
                k: "raw",
                note,
                headers,
                body,
                status: answer.response.status,
                answer: answer.text,
                contentType: answer.response.headers["content-type"] ?? null,
                authenticate: answer.response.headers["www-authenticate"] ?? null,
              });
            }),
          list: (as: string, headers: Record<string, string> = {}) =>
            Effect.gen(function* () {
              const answer = yield* post(
                { jsonrpc: "2.0", id: ++id, method: "tools/list", params: {} },
                {
                  authorization: `Bearer token:${as}`,
                  "mcp-session-id": yield* session(as),
                  "mcp-protocol-version": "2025-06-18",
                  ...headers,
                },
              );
              steps.push({
                k: "list",
                as,
                headers,
                names: JSON.parse(answer.text).result.tools.map((tool: any) => tool.name),
              });
            }),
          call: (
            tool: string,
            args: any,
            options: { as?: string; advance?: string; during?: any; headers?: Record<string, string> } = {},
          ) =>
            Effect.gen(function* () {
              const as = options.as ?? "thread:caller";
              const headers = {
                authorization: `Bearer token:${as}`,
                "mcp-session-id": yield* session(as),
                "mcp-protocol-version": "2025-06-18",
                ...options.headers,
              };
              hooks.take();
              const request = post(
                { jsonrpc: "2.0", id: ++id, method: "tools/call", params: { name: tool, arguments: args } },
                headers,
              );
              const fiber = yield* Effect.forkScoped(request);
              if (options.during !== undefined) {
                yield* pause(400);
                yield* options.during;
              }
              if (options.advance !== undefined) {
                yield* pause(400);
                yield* TestClock.adjust(options.advance as any);
              }
              // A call that waits for time gets it.
              let waited = 0;
              for (let quiet = 0; fiber.pollUnsafe() === undefined; quiet += 50) {
                yield* pause(50);
                if (quiet < 3000 || waited >= 900) continue;
                quiet = 0;
                waited += 15;
                yield* TestClock.adjust("15 seconds");
              }
              const { response, text } = yield* Fiber.join(fiber);
              const answers = [...text.matchAll(/^data: (.*)$/gm)].map((match) => match[1]!);
              const data = answers.find((line) => !line.includes('"method":')) ?? answers.at(-1) ?? text;
              let reply: any = data;
              try {
                reply = JSON.parse(data);
              } catch {}
              steps.push({
                k: "call",
                tool,
                arguments: args,
                as,
                ...(options.headers === undefined ? {} : { headers: options.headers }),
                ...(options.advance === undefined ? {} : { advance: options.advance }),
                ...(waited === 0 ? {} : { waited }),
                did: hooks.take(),
                status: response.status,
                reply: reply?.result ?? reply?.error ?? reply,
                failed: reply?.error !== undefined,
              });
              // One second per call, so that times tell the calls apart.
              yield* TestClock.adjust("1 second");
              return reply?.result?.structuredContent ?? reply;
            }),
        };
        yield* scenario.run(world as any);
      });
      const recorded = body.pipe(
        Effect.ensuring(
          Effect.sync(() => {
            const text = steps.map((step) => JSON.stringify(step)).join("\n");
            const home = root.replaceAll("\\", "\\\\");
            fs.writeFileSync(
              path.join(out, `${scenario.name}.jsonl`),
              `${JSON.stringify({ k: "scenario", name: scenario.name, settings: (scenario as any).settings ?? {} })}\n${text}\n`
                .replaceAll(home.replaceAll("\\", "\\\\"), "<root>")
                .replaceAll(home, "<root>")
                .replaceAll(root.replaceAll("\\", "/"), "<root>")
                .replaceAll(/[A-Z]:(?:\\+[\w.-]+)+?\\+t3-orchestrator-v2-mcp-record-\w+/g, "<server>")
                .replaceAll(/[A-Z]:(?:\\+[\w.-]+)+?\\+vanish-mcp-record-\w+/g, "<root>"),
            );
          }),
        ),
        Effect.provide(Layer.mergeAll(layerServices, layerHttp)),
        Effect.provide(layerNode),
        Effect.scoped,
      );
      // Before the services start: a repeating job would catch up with every step of the jump.
      return TestClock.setTime(START).pipe(Effect.andThen(recorded)) as any;
    },
    Number(process.env.VANISH_TIMEOUT ?? 120_000),
  );
}
