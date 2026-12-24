// The TypeScript client of the apps against the whole server, built with `ts-client`:
//   node client.mjs <http base url> <folder of a project>
// Every answer passes the client's own schemas.
import * as NodeModule from "node:module";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";
import * as NodeUtil from "node:util";

const here = NodePath.dirname(NodeURL.fileURLToPath(import.meta.url));
const repo = process.env.VANISH_REPO ?? NodePath.resolve(here, "../../../../..");
const repoUrl = (path) => NodeURL.pathToFileURL(NodePath.join(repo, path)).href;

// Bare imports in this file resolve as they would from the client runtime.
NodeModule.registerHooks({
  resolve(specifier, context, nextResolve) {
    if (context.parentURL === import.meta.url && !/^(node:|file:|\.)/.test(specifier)) {
      return nextResolve(specifier, {
        ...context,
        parentURL: repoUrl("packages/client-runtime/src/rpc/session.ts"),
      });
    }
    return nextResolve(specifier, context);
  },
});

const [Effect, Layer, Schedule, Stream, Fiber] = await Promise.all(
  ["Effect", "Layer", "Schedule", "Stream", "Fiber"].map(
    (name) => import(`effect/${name}`),
  ),
);
const { RpcClient, RpcSerialization } = await import("effect/rpc");
const Socket = await import("effect/socket/Socket");
const src = (path) => import(repoUrl(`packages/client-runtime/src/${path}`));
const remote = await src("authorization/remote.ts");
const { layerRemoteHttpClient } = await src("rpc/http.ts");
const { fetchRemoteEnvironmentDescriptor } = await src("environment/descriptor.ts");
const { makeWsRpcProtocolClient } = await src("rpc/protocol.ts");
const { joinSocketFrameParts } = await import(repoUrl("packages/shared/src/socketFrameParts.ts"));

const [httpBaseUrl, folder] = process.argv.slice(2);
const wsBaseUrl = httpBaseUrl.replace(/^http/, "ws");

const check = (condition, what) => {
  if (!condition) throw new Error(`failed: ${what}`);
};

const connect = (socketUrl) =>
  Effect.gen(function* () {
    const url = new URL(socketUrl);
    url.searchParams.set("orchestrationProtocol", "2");
    url.searchParams.set("frameParts", "1");
    url.searchParams.set("ackWindow", "4");
    const layerSocket = Layer.effect(
      Socket.Socket,
      Effect.map(Effect.service(Socket.Socket), joinSocketFrameParts),
    ).pipe(
      Layer.provide(Socket.layerWebSocket(url.toString(), { openTimeout: "5 seconds" })),
      Layer.provide(Socket.layerWebSocketConstructorGlobal),
    );
    const layerProtocol = Layer.effect(
      RpcClient.Protocol,
      RpcClient.makeProtocolSocket({ retryPolicy: Schedule.recurs(0) }),
    ).pipe(Layer.provide(Layer.mergeAll(layerSocket, RpcSerialization.layerJson)));
    const context = yield* Layer.build(layerProtocol);
    return yield* makeWsRpcProtocolClient.pipe(Effect.provide(context));
  });

const signIn = Effect.gen(function* () {
  const session = yield* remote.bootstrapRemoteBearerSession({
    httpBaseUrl,
    credential: "none",
    clientMetadata: { label: "Conformance", deviceType: "desktop", os: "Windows" },
  });
  return session.access_token;
});

const socket = (bearerToken) =>
  Effect.gen(function* () {
    const socketUrl = yield* remote.resolveRemoteWebSocketConnectionUrl({
      httpBaseUrl,
      wsBaseUrl,
      bearerToken,
    });
    return yield* connect(socketUrl);
  });

const passed = (what) => console.log(`ok ${what}`);

/** Follows a stream until `found` says so. */
const until = (stream, what, found) =>
  stream.pipe(
    Stream.filter(found),
    Stream.take(1),
    Stream.runCollect,
    Effect.timeout("60 seconds"),
    Effect.tap((items) => Effect.sync(() => check([...items].length === 1, what))),
  );

const scenarios = Effect.gen(function* () {
  yield* fetchRemoteEnvironmentDescriptor({ httpBaseUrl });
  const bearerToken = yield* signIn;
  const client = yield* socket(bearerToken);
  passed("connected");

  const config = yield* client["server.getConfig"]({});
  const replay = config.providers.find((provider) => provider.instanceId === "devReplay");
  check(replay?.status === "ready", "the replay agent is ready");
  yield* until(client["subscribeServerConfig"]({}), "no config", () => true);
  yield* until(client["subscribeServerLifecycle"]({}), "no lifecycle", (event) => event.type === "ready");
  const settings = yield* client["server.updateSettings"]({ patch: { environmentName: "Desk" } });
  check(settings.environmentName === "Desk", "settings");
  passed("config and settings");

  yield* client["projects.mutate"]({
    type: "project.create",
    commandId: "command:project",
    projectId: "project-one",
    title: "One",
    workspaceRoot: folder,
  });
  const written = { cwd: folder, relativePath: "notes.txt", contents: "hello" };
  yield* client["projects.writeFile"](written);
  const read = yield* client["projects.readFile"]({ cwd: folder, relativePath: "notes.txt" });
  check(read.contents === "hello", "file");
  const tools = yield* client["tools.list"]({ projectId: "project-one" });
  check(tools.mcpServers.length === 0, "tools");
  passed("project and files");

  const made = { createdBy: "user", creationSource: "web", threadId: "thread-one" };
  yield* client["orchestration.dispatchCommand"]({
    ...made,
    type: "thread.create",
    commandId: "command:thread",
    projectId: "project-one",
    title: "A chat",
    modelSelection: { instanceId: "devReplay", model: "reply" },
    runtimeMode: "full-access",
    interactionMode: "default",
    branch: null,
    worktreePath: null,
  });
  const said = yield* Effect.forkScoped(
    until(client["orchestration.subscribeThread"]({ threadId: "thread-one" }), "no answer", (item) =>
      JSON.stringify(item).includes("You wrote: Good morning"),
    ),
  );
  const listed = yield* Effect.forkScoped(
    until(client["orchestration.subscribeShell"]({}), "not in the list", (item) =>
      JSON.stringify(item).includes("thread-one"),
    ),
  );
  yield* client["orchestration.dispatchCommand"]({
    ...made,
    type: "message.dispatch",
    commandId: "command:message",
    messageId: "message-one",
    text: "Good morning",
    attachments: [],
    dispatchMode: { type: "start_immediately" },
  });
  yield* Fiber.join(said);
  yield* Fiber.join(listed);
  passed("a turn with its answer");

  const chat = yield* client["orchestration.getThreadProjection"]({ threadId: "thread-one" }).pipe(
    Effect.repeat({
      until: (chat) => chat.runs[0]?.status === "completed",
      schedule: Schedule.spaced("50 millis"),
    }),
    Effect.timeout("60 seconds"),
  );
  check(chat.turnItems.length > 1, "items");
  const found = yield* client["orchestration.searchThreads"]({ query: "morning" });
  check(JSON.stringify(found).includes("thread-one"), "search");
  passed("projection and search");

  const missing = yield* Effect.exit(client["device.list"]({}));
  check(NodeUtil.inspect(missing, { depth: 9 }).includes("not available yet"), "a missing method");
  yield* client["server.getConfig"]({});
  passed("a method that is not there");
});

await Effect.runPromise(
  Effect.scoped(scenarios).pipe(Effect.provide(layerRemoteHttpClient(fetch))),
);
process.exit(0);
