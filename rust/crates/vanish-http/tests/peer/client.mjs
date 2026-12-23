// The TypeScript client code of the app, against a vanish-http server built with `ts-client`:
//   node client.mjs <http base url> [idle]
// With `idle` it opens ten sockets, prints "idle" and waits for stdin to close.
import * as NodeModule from "node:module";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";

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

const [Effect, Layer, Schedule] = await Promise.all(
  ["Effect", "Layer", "Schedule"].map(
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

const [httpBaseUrl, mode] = process.argv.slice(2);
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

const write = (client) =>
  client["terminal.write"]({ threadId: "thread", terminalId: "default", data: "x" });

const passed = (what) => console.log(`ok ${what}`);

const idle = Effect.gen(function* () {
  const bearerToken = yield* signIn;
  for (let index = 0; index < 10; index += 1) {
    yield* write(yield* socket(bearerToken));
  }
  console.log("idle");
  yield* Effect.promise(() => new Promise((done) => process.stdin.on("end", done).resume()));
});

const scenarios = Effect.gen(function* () {
  const descriptor = yield* fetchRemoteEnvironmentDescriptor({ httpBaseUrl });
  check(descriptor.orchestrationProtocolVersion === 2, "protocol version");
  check(descriptor.capabilities.wsAckWindow === 4, "ack window");
  passed("descriptor");

  const bearerToken = yield* signIn;
  const state = yield* remote.fetchRemoteSessionState({ httpBaseUrl, bearerToken });
  check(state.authenticated && state.permissions.includes("access:write"), "session state");
  passed("signed in");

  yield* write(yield* socket(bearerToken));
  passed("socket call");

  const old = yield* Effect.promise(() => fetch(`${httpBaseUrl}/ws`));
  const body = yield* Effect.promise(() => old.json());
  check(old.status === 426 && body.code === "orchestration_protocol_incompatible", "426");
  passed("protocol refusal");
});

await Effect.runPromise(
  Effect.scoped(mode === "idle" ? idle : scenarios).pipe(
    Effect.provide(layerRemoteHttpClient(fetch)),
  ),
);
process.exit(0);
