// TypeScript peer for the conformance tests: the real Effect RPC server and client, wired as
// apps/server/src/ws.ts and packages/client-runtime/src/rpc/session.ts wire them.
//
//   node peer.mjs server             listen on 127.0.0.1:0, print {"port":n}, stop when stdin closes
//   node peer.mjs client <ws url>    run the client scenarios, print one JSON line per scenario
//   node peer.mjs record <out dir>   run both against each other and write wire fixtures
import * as NodeFs from "node:fs";
import * as NodeHttp from "node:http";
import * as NodeModule from "node:module";
import * as NodeNet from "node:net";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";

const here = NodePath.dirname(NodeURL.fileURLToPath(import.meta.url));
const repo = process.env.VANISH_REPO ?? NodePath.resolve(here, "../../../../..");
const repoUrl = (path) => NodeURL.pathToFileURL(NodePath.join(repo, path)).href;

// Bare imports in this file resolve as they would from apps/server.
NodeModule.registerHooks({
  resolve(specifier, context, nextResolve) {
    if (context.parentURL === import.meta.url && !/^(node:|file:|\.)/.test(specifier)) {
      return nextResolve(specifier, { ...context, parentURL: repoUrl("apps/server/src/bin.ts") });
    }
    return nextResolve(specifier, context);
  },
});

const [Effect, Stream, Schema, Layer, Schedule, Scope, Exit, Cause, Duration] = await Promise.all(
  ["Effect", "Stream", "Schema", "Layer", "Schedule", "Scope", "Exit", "Cause", "Duration"].map(
    (name) => import(`effect/${name}`),
  ),
);
const { Rpc, RpcGroup, RpcClient, RpcSerialization, RpcServer } = await import("effect/rpc");
const Socket = await import("effect/socket/Socket");
const HttpRouter = await import("effect/http/HttpRouter");
const HttpServerRequest = await import("effect/http/HttpServerRequest");
const NodeHttpServer = await import("@effect/platform-node/NodeHttpServer");
const NodeSocket = await import("@effect/platform-node/NodeSocket");
const NodeRuntime = await import("@effect/platform-node/NodeRuntime");
const FrameParts = await import(repoUrl("packages/shared/src/socketFrameParts.ts"));
const { withSocketHeartbeat } = await import(repoUrl("apps/server/src/socketHeartbeat.ts"));
const { withOutputWindow } = await import(repoUrl("apps/server/src/terminal/OutputProtocol.ts"));
const { WS_METHODS, ORCHESTRATION_V2_WS_METHODS } = await import(
  repoUrl("packages/contracts/src/index.ts")
);

const TERMINAL = WS_METHODS.terminalAttach;
const THREAD = ORCHESTRATION_V2_WS_METHODS.subscribeThread;

const unary = (tag) =>
  Rpc.make(tag, { payload: Schema.Json, success: Schema.Json, error: Schema.Json });
const stream = (tag) =>
  Rpc.make(tag, { payload: Schema.Json, success: Schema.Json, error: Schema.Json, stream: true });

const Group = RpcGroup.make(
  unary("echo"),
  unary("fail"),
  unary("die"),
  unary("sleep"),
  unary("stats"),
  unary("drop"),
  unary("freeze"),
  stream("count"),
  stream("forever"),
  stream(TERMINAL),
  stream(THREAD),
);
// Only the client knows this one, so the server answers it as an unknown tag.
const ClientGroup = Group.add(unary("missing"));

// ---------------------------------------------------------------- server

const item = (index, size) => ({ i: index, pad: "x".repeat(size) });
const terminalEvent = (index, size) => ({
  type: "output",
  threadId: "thread-1",
  terminalId: "default",
  data: `${index}:`.padEnd(size, "y"),
});

const makeHandlers = (state, sockets) =>
  Group.toLayer({
    echo: (payload) => Effect.succeed(payload),
    fail: (payload) => Effect.fail(payload),
    die: (payload) => Effect.die(new Error(String(payload.message))),
    sleep: (payload) =>
      Effect.sleep(payload.ms).pipe(
        Effect.as(payload),
        Effect.onInterrupt(() => Effect.sync(() => void (state.interrupted += 1))),
      ),
    stats: () => Effect.sync(() => ({ ...state })),
    drop: () =>
      Effect.sync(() => {
        for (const socket of sockets) socket.destroy();
        return null;
      }),
    freeze: (payload) =>
      Effect.sync(() => {
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, payload.ms);
        return null;
      }),
    count: ({ n, size = 0, batch = 1, failAfter, dieAfter }) => {
      let source = Stream.range(0, n - 1).pipe(
        Stream.map((index) => item(index, size)),
        Stream.tap(() => Effect.sync(() => void (state.produced += 1))),
        // After the tap, which would split the chunks again.
        Stream.rechunk(batch),
      );
      if (failAfter !== undefined) {
        source = Stream.take(source, failAfter).pipe(
          Stream.concat(Stream.fail({ reason: "stopped", after: failAfter })),
        );
      }
      if (dieAfter !== undefined) {
        source = Stream.take(source, dieAfter).pipe(Stream.concat(Stream.die("boom")));
      }
      return source;
    },
    forever: () =>
      Stream.concat(Stream.succeed("started"), Stream.never).pipe(
        Stream.ensuring(Effect.sync(() => void (state.interrupted += 1))),
      ),
    [TERMINAL]: ({ n, size }) =>
      Stream.range(0, n - 1).pipe(
        Stream.map((index) => terminalEvent(index, size)),
        Stream.rechunk(1),
        Stream.tap(() => Effect.sync(() => void (state.produced += 1))),
      ),
    [THREAD]: ({ n, size = 0 }) =>
      Stream.range(0, n - 1).pipe(
        Stream.map((index) => item(index, size)),
        Stream.rechunk(1),
        Stream.tap(() => Effect.sync(() => void (state.produced += 1))),
      ),
  });

const tapSocket = (socket, log) =>
  Socket.make({
    reader: Effect.map(socket.reader, (reader) => ({
      upgrade: reader.upgrade,
      pull: Effect.map(reader.pull, (frames) => {
        for (const frame of frames) log("client", frame);
        return frames;
      }),
    })),
    writer: Effect.map(socket.writer, (writer) => ({
      write: (chunk) =>
        Effect.suspend(() => {
          if (!Socket.isCloseEvent(chunk)) log("server", chunk);
          return writer.write(chunk);
        }),
      writeAll: (chunks) =>
        Effect.suspend(() => {
          for (const chunk of chunks) log("server", chunk);
          return writer.writeAll(chunks);
        }),
    })),
  });

/** Serves the test group the way ws.ts serves the real one. Returns the port. */
const serve = (options) =>
  Effect.gen(function* () {
    const state = { produced: 0, interrupted: 0 };
    const sockets = new Set();
    const server = NodeHttp.createServer();
    server.on("upgrade", (_request, socket) => {
      sockets.add(socket);
      socket.on("close", () => sockets.delete(socket));
    });
    const route = HttpRouter.add(
      "GET",
      "/ws",
      Effect.gen(function* () {
        const request = yield* HttpServerRequest.HttpServerRequest;
        const url = new URL(request.url, "http://127.0.0.1");
        const ackWindow = FrameParts.parseSocketAckWindow(url.searchParams.get("ackWindow"));
        const rpc = yield* Effect.gen(function* () {
          const { protocol, httpEffect } = yield* RpcServer.makeProtocolWithHttpEffectWebsocket;
          yield* RpcServer.make(Group, { disableTracing: true, disableFatalDefects: true }).pipe(
            Effect.provide(makeHandlers(state, sockets)),
            Effect.provideService(RpcServer.Protocol, withOutputWindow(protocol, { ackWindow })),
            Effect.forkScoped,
          );
          return httpEffect;
        }).pipe(Effect.provide(RpcSerialization.layerJson));
        const splitFrames = url.searchParams.has("frameParts");
        return yield* rpc.pipe(
          Effect.provideService(
            HttpServerRequest.HttpServerRequest,
            Object.create(request, {
              upgrade: {
                value: Effect.map(request.upgrade, (socket) => {
                  const tapped = options.log ? tapSocket(socket, options.log) : socket;
                  return withSocketHeartbeat(
                    splitFrames ? FrameParts.splitLargeSocketFrames(tapped) : tapped,
                  );
                }),
              },
            }),
          ),
        );
      }),
    );
    yield* Layer.build(
      HttpRouter.serve(route, { disableListenLog: true, disableLogger: true }).pipe(
        Layer.provide(
          NodeHttpServer.layer(() => server, {
            host: "127.0.0.1",
            port: 0,
            gracefulShutdownTimeout: 0,
            websocket: { perMessageDeflate: true },
          }),
        ),
      ),
    );
    return server.address().port;
  });

// ---------------------------------------------------------------- client

/** The ack batching of session.ts, around the stock protocol. */
const connect = (url, { ackWindow = 4 } = {}) =>
  Effect.gen(function* () {
    const socketUrl = new URL(url);
    socketUrl.searchParams.set("frameParts", "1");
    socketUrl.searchParams.set("ackWindow", "4");
    const layerSocket = Layer.effect(
      Socket.Socket,
      Effect.map(Effect.service(Socket.Socket), FrameParts.joinSocketFrameParts),
    ).pipe(
      Layer.provide(Socket.layerWebSocket(socketUrl.toString(), { openTimeout: "15 seconds" })),
      Layer.provide(NodeSocket.layerWebSocketConstructor),
    );
    const byteWindowed = new Set();
    const acked = new Map();
    const layerProtocol = Layer.effect(
      RpcClient.Protocol,
      RpcClient.makeProtocolSocket({
        retryTransientErrors: false,
        retryPolicy: Schedule.recurs(0),
      }).pipe(
        Effect.map((protocol) => ({
          ...protocol,
          send: (clientId, request, transferables) =>
            Effect.suspend(() => {
              if (request._tag === "Request") {
                if (FrameParts.SOCKET_BYTE_WINDOWED_STREAMS.has(request.tag)) {
                  byteWindowed.add(String(request.id));
                } else {
                  acked.set(String(request.id), 0);
                }
              }
              if (request._tag === "Ack" && !byteWindowed.has(String(request.requestId))) {
                const id = String(request.requestId);
                const next = (acked.get(id) ?? 0) + 1;
                if (next < ackWindow) {
                  acked.set(id, next);
                  return Effect.void;
                }
                acked.set(id, 0);
              }
              return protocol.send(clientId, request, transferables);
            }),
        })),
      ),
    ).pipe(Layer.provide(Layer.mergeAll(layerSocket, RpcSerialization.layerJson)));
    const context = yield* Layer.build(layerProtocol);
    return yield* RpcClient.make(ClientGroup, { disableTracing: true }).pipe(Effect.provide(context));
  });

const describe = (exit) => {
  if (Exit.isSuccess(exit)) return { ok: true, value: exit.value === undefined ? null : exit.value };
  return {
    ok: false,
    causes: exit.cause.reasons.map((reason) => {
      if (reason._tag === "Fail") {
        const error = reason.error;
        return error?._tag === "RpcClientError"
          ? { tag: "Client", reason: error.reason._tag }
          : { tag: "Fail", error };
      }
      if (reason._tag === "Die") {
        const defect = reason.defect;
        return {
          tag: "Die",
          defect: defect instanceof Error ? { name: defect.name, message: defect.message } : defect,
        };
      }
      return { tag: "Interrupt" };
    }),
  };
};

/** Each scenario returns what the client observed. */
const scenarios = (url, sizes) => {
  const use = (body) => Effect.scoped(Effect.flatMap(connect(url), body));
  const collect = (source) =>
    Effect.gen(function* () {
      const values = [];
      const exit = yield* Stream.runForEach(source, (value) =>
        Effect.sync(() => void values.push(value)),
      ).pipe(Effect.exit);
      return { values, exit: describe(exit) };
    });
  return {
    echo: use((client) =>
      Effect.exit(
        client.echo({ text: 'h\u00e9 \u20ac \ud83d\ude00 " \\ \n \u001e', list: [1, -2.5, true, null], o: {} }),
      ).pipe(Effect.map(describe)),
    ),
    nothing: use((client) => Effect.exit(client.echo(null)).pipe(Effect.map(describe))),
    fail: use((client) =>
      Effect.exit(client.fail({ reason: "nope", code: 7 })).pipe(Effect.map(describe)),
    ),
    die: use((client) =>
      Effect.exit(client.die({ message: "kaput" })).pipe(Effect.map(describe)),
    ),
    unknown: use((client) => Effect.exit(client.missing(null)).pipe(Effect.map(describe))),
    stream: use((client) => collect(client.count({ n: 10, batch: 1 }))),
    batched: use((client) => collect(client.count({ n: 10, batch: 3 }))),
    empty: use((client) => collect(client.count({ n: 0 }))),
    streamFail: use((client) => collect(client.count({ n: 10, failAfter: 3 }))),
    streamDie: use((client) => collect(client.count({ n: 10, dieAfter: 2 }))),
    slow: use((client) =>
      Effect.gen(function* () {
        const before = (yield* client.stats(null)).produced;
        let stalledAt;
        let seen = 0;
        yield* Stream.runForEach(client.count({ n: sizes.slow }), () =>
          Effect.gen(function* () {
            seen += 1;
            if (seen === 1) {
              yield* Effect.sleep(sizes.stallMs);
              stalledAt = (yield* client.stats(null)).produced - before;
            }
          }),
        );
        return { stalledAt, seen };
      }),
    ),
    interrupt: use((client) =>
      Effect.gen(function* () {
        const before = (yield* client.stats(null)).interrupted;
        const first = yield* Stream.runCollect(Stream.take(client.forever(null), 1));
        let after = before;
        for (let tries = 0; tries < 200 && after === before; tries++) {
          yield* Effect.sleep(10);
          after = (yield* client.stats(null)).interrupted;
        }
        const sleeping = yield* client.sleep({ ms: 60000 }).pipe(Effect.timeoutOption(100));
        let slept = after;
        for (let tries = 0; tries < 200 && slept === after; tries++) {
          yield* Effect.sleep(10);
          slept = (yield* client.stats(null)).interrupted;
        }
        const alive = yield* client.echo("alive");
        return {
          first,
          streamInterrupted: after - before,
          unaryInterrupted: slept - after,
          timedOut: sleeping._tag === "None",
          alive,
        };
      }),
    ),
    terminal: use((client) =>
      Effect.gen(function* () {
        const before = (yield* client.stats(null)).produced;
        let stalledAt;
        let seen = 0;
        let bytes = 0;
        yield* Stream.runForEach(
          client[TERMINAL]({ n: sizes.terminal, size: sizes.terminalSize }),
          (event) =>
            Effect.gen(function* () {
              seen += 1;
              bytes += event.data.length;
              if (seen === 1) {
                yield* Effect.sleep(sizes.stallMs);
                stalledAt = (yield* client.stats(null)).produced - before;
              }
            }),
        );
        return { stalledAt, seen, bytes };
      }),
    ),
    thread: use((client) => collect(client[THREAD]({ n: 20, size: 3 }))),
    large: use((client) =>
      Effect.gen(function* () {
        const text = "a\u00e9\u20ac\ud83d\ude00".repeat(sizes.large);
        const back = yield* client.echo({ text });
        const streamed = yield* Stream.runCollect(client.count({ n: 3, size: sizes.large * 8 }));
        return {
          length: back.text.length,
          equal: back.text === text,
          streamed: streamed.map((value) => value.pad.length),
        };
      }),
    ),
    // Recorded as wire fixtures: deterministic, so no timing shows in the frames.
    acks: use((client) => collect(client.count({ n: 13 }))),
    terminalAcks: use((client) => collect(client[TERMINAL]({ n: 5, size: 40 }))),
    cancelStream: use((client) =>
      Effect.gen(function* () {
        const first = yield* Stream.runCollect(Stream.take(client.forever(null), 1));
        yield* Effect.sleep(50);
        return first;
      }),
    ),
    cancelCall: use((client) =>
      Effect.gen(function* () {
        const sleeping = yield* client.sleep({ ms: 60000 }).pipe(Effect.timeoutOption(100));
        yield* Effect.sleep(50);
        return { timedOut: sleeping._tag === "None" };
      }),
    ),
    idle: use((client) =>
      Effect.sleep(5500).pipe(Effect.andThen(client.echo("after idle")), Effect.exit, Effect.map(describe)),
    ),
    concurrent: use((client) =>
      Effect.gen(function* () {
        const results = yield* Effect.all(
          Array.from({ length: 40 }, (_, index) => client.echo({ index })),
          { concurrency: "unbounded" },
        );
        return { count: results.length, ordered: results.every((r, index) => r.index === index) };
      }),
    ),
  };
};

const Fiber = await import("effect/Fiber");
const dropScenario = (url) =>
  Effect.gen(function* () {
    const dropped = yield* Effect.scoped(
      Effect.gen(function* () {
        const client = yield* connect(url);
        const pending = yield* client.sleep({ ms: 60000 }).pipe(Effect.exit, Effect.forkChild);
        yield* client.echo(1);
        yield* client.drop(null).pipe(Effect.exit, Effect.forkChild);
        return describe(yield* Fiber.join(pending));
      }),
    );
    const again = yield* Effect.scoped(
      Effect.flatMap(connect(url), (client) => client.echo("back")),
    );
    return { dropped, again };
  });

const recordOnly = ["acks", "terminalAcks", "cancelStream", "cancelCall", "idle"];

const runClient = (url, sizes, emit, only) =>
  Effect.gen(function* () {
    const all = { ...scenarios(url, sizes), drop: dropScenario(url) };
    for (const [name, scenario] of Object.entries(all)) {
      if (only ? !only.includes(name) : recordOnly.includes(name)) continue;
      const exit = yield* scenario.pipe(Effect.timeout("60 seconds"), Effect.exit);
      emit(name, Exit.isSuccess(exit) ? exit.value : { harness: Cause.pretty(exit.cause) });
    }
  });

// ---------------------------------------------------------------- entry

const [mode, argument] = process.argv.slice(2);
const print = (value) => process.stdout.write(`${JSON.stringify(value)}\n`);
const fullSizes = { slow: 500, stallMs: 300, terminal: 60, terminalSize: 30000, large: 60000 };

if (mode === "server") {
  process.stdin.on("end", () => process.exit(0));
  process.stdin.resume();
  NodeRuntime.runMain(
    Effect.scoped(
      Effect.gen(function* () {
        print({ port: yield* serve({}) });
        yield* Effect.never;
      }),
    ),
  );
} else if (mode === "client") {
  await Effect.runPromise(
    runClient(argument, fullSizes, (name, result) => print({ name, result })),
  );
  process.exit(0);
} else if (mode === "record") {
  const record = await import("./record.mjs");
  await record.run({ Effect, serve, runClient, outDir: argument, repo, repoUrl });
  process.exit(0);
} else {
  throw new Error("usage: node peer.mjs server | client <url> | record <dir>");
}
