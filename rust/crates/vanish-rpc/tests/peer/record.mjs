// Writes the wire fixtures under tests/fixtures by running the TypeScript code. Used by
// `node peer.mjs record <dir>`.
import * as NodeCrypto from "node:crypto";
import * as NodeFs from "node:fs";
import * as NodeModule from "node:module";
import * as NodeNet from "node:net";
import * as NodePath from "node:path";

export async function run({ Effect, serve, runClient, outDir, repo, repoUrl }) {
  NodeFs.mkdirSync(outDir, { recursive: true });
  const save = (name, value) =>
    NodeFs.writeFileSync(NodePath.join(outDir, name), `${JSON.stringify(value, null, 1)}\n`);

  // ws is what NodeHttpServer and so the real server use.
  const platformNode = NodeFs.realpathSync(
    NodePath.join(repo, "apps/server/node_modules/@effect/platform-node"),
  );
  const WS = NodeModule.createRequire(NodePath.join(platformNode, "package.json"))("ws");

  await recordSessions({ Effect, serve, runClient, save });
  await recordMisbehaviour({ Effect, serve, save, WS });
  await recordParts({ repoUrl, save });
  await recordDeflate({ save, WS });
}

/** Frames between the TS client and the TS server, one scenario per connection. */
async function recordSessions({ Effect, serve, runClient, save }) {
  const names = [
    "echo",
    "nothing",
    "fail",
    "die",
    "unknown",
    "stream",
    "batched",
    "empty",
    "streamFail",
    "streamDie",
    "acks",
    "terminalAcks",
    "large",
    "cancelStream",
    "cancelCall",
    "idle",
  ];
  let frames = [];
  const sessions = {};
  await Effect.runPromise(
    Effect.scoped(
      Effect.gen(function* () {
        const port = yield* serve({
          log: (from, frame) =>
            frames.push({
              from,
              text: typeof frame === "string" ? frame : new TextDecoder().decode(frame),
            }),
        });
        const url = `ws://127.0.0.1:${port}/ws`;
        for (const name of names) {
          frames = [];
          let observed;
          yield* runClient(
            url,
            { large: 5500 },
            (_, result) => (observed = result),
            [name],
          );
          yield* Effect.sleep(200);
          sessions[name] = { observed, frames };
        }
      }),
    ),
  );
  for (const name of names) save(`session-${name}.json`, sessions[name]);
}

/** What the TS server does with input the TS client never sends, over a bare `ws` socket. */
async function recordMisbehaviour({ Effect, serve, save, WS }) {
  const request = (id, tag, payload) =>
    JSON.stringify({ _tag: "Request", id, tag, payload, headers: [] });
  const cases = {
    notJson: ["{nope", '{"_tag":"Ping"}'],
    unknownTag: ['{"_tag":"Nope"}', '{"nothing":1}'],
    badId: ['{"_tag":"Request","tag":"echo","payload":1,"headers":[]}'],
    stringId: [request("abc", "echo", 1), request("abd", "nope", 1)],
    batch: ['[{"_tag":"Ping"},{"_tag":"Ping"}]'],
    binary: [Buffer.from(request(1, "echo", "from bytes"))],
    strayAckAndInterrupt: [
      '{"_tag":"Ack","requestId":9}',
      '{"_tag":"Interrupt","requestId":9}',
      '{"_tag":"Eof"}',
      '{"_tag":"Ping"}',
    ],
    duplicateId: [request(1, "sleep", { ms: 60000 }), request(1, "sleep", { ms: 60000 })],
    unwindowedStream: [
      request(1, "count", { n: 3 }),
      '{"_tag":"Ack","requestId":1}',
      '{"_tag":"Ack","requestId":1}',
      '{"_tag":"Ack","requestId":1}',
    ],
  };
  const out = {};
  await Effect.runPromise(
    Effect.scoped(
      Effect.gen(function* () {
        const port = yield* serve({});
        for (const [name, sends] of Object.entries(cases)) {
          out[name] = yield* Effect.promise(
            () =>
              new Promise((resolve) => {
                const socket = new WS(`ws://127.0.0.1:${port}/ws`);
                const steps = [];
                let close = null;
                socket.on("message", (data) => steps.push({ from: "server", text: String(data) }));
                socket.on("close", (code) => {
                  close = code;
                });
                socket.on("open", async () => {
                  for (const send of sends) {
                    const binary = typeof send !== "string";
                    steps.push({ from: "client", text: String(send), ...(binary && { binary }) });
                    socket.send(send);
                    await new Promise((done) => setTimeout(done, 100));
                  }
                  const serverClose = close;
                  socket.on("close", () => resolve({ steps, close: serverClose }));
                  if (serverClose === null) socket.close(1000);
                  else resolve({ steps, close: serverClose });
                });
              }),
          );
        }
      }),
    ),
  );
  save("misbehaviour.json", out);
}

/** How the server splits long frames. Inputs are [text, repeat] pairs to keep the file small. */
async function recordParts({ repoUrl, save }) {
  const { splitSocketFrame, SOCKET_FRAME_PART_BYTES } = await import(
    repoUrl("packages/shared/src/socketFrameParts.ts")
  );
  const payload = SOCKET_FRAME_PART_BYTES - 1;
  const inputs = [
    [["a", payload]],
    [["a", payload + 1]],
    [["a", SOCKET_FRAME_PART_BYTES + 5]],
    [["a", payload * 3]],
    [["é€😀x", 16 * 1024]],
    [
      ["a", payload * 2 + 10],
      ["é€😀", 20 * 1024],
    ],
    [
      ["é€😀", 1],
      ["a", payload * 2],
      ["é€😀", 20 * 1024],
      ["a", payload],
    ],
    [
      ["é", 1],
      ["ab€cdefghijklmnopqrstuv😀xyz", 6 * 1024],
    ],
    [["€", 16385]],
    [["😀", 40000]],
  ];
  save(
    "frame-parts.json",
    inputs.map((segments) => {
      const parts = splitSocketFrame(segments.map(([text, count]) => text.repeat(count)).join(""));
      return {
        segments,
        parts: parts.map((part) => ({
          bytes: Buffer.byteLength(part),
          sha256: NodeCrypto.createHash("sha256").update(part).digest("hex"),
        })),
      };
    }),
  );
}

/** Raw bytes between a `ws` client and server with the server's compression settings. */
async function recordDeflate({ save, WS }) {
  const server = new WS.WebSocketServer({ host: "127.0.0.1", port: 0, perMessageDeflate: true });
  await new Promise((done) => server.once("listening", done));

  // The answers to different offers.
  const offers = [
    "permessage-deflate; client_max_window_bits",
    "permessage-deflate",
    "permessage-deflate; server_no_context_takeover; client_no_context_takeover",
    "permessage-deflate; server_max_window_bits=10; client_max_window_bits=12",
    "x-webkit-frame, permessage-deflate; client_max_window_bits",
    "permessage-deflate; unknown_parameter, permessage-deflate",
    "x-other",
  ];
  const answers = [];
  for (const offer of offers) {
    answers.push({
      offer,
      ...(await new Promise((resolve) => {
        const socket = NodeNet.connect(server.address().port, "127.0.0.1");
        socket.on("connect", () =>
          socket.write(
            "GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
              "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n" +
              `Sec-WebSocket-Extensions: ${offer}\r\n\r\n`,
          ),
        );
        socket.once("data", (data) => {
          const head = String(data);
          socket.destroy();
          resolve({
            status: Number(head.split(" ")[1]),
            accept: /sec-websocket-accept: (.*)\r/i.exec(head)?.[1] ?? null,
            extensions: /sec-websocket-extensions: (.*)\r/i.exec(head)?.[1] ?? null,
          });
        });
      })),
    });
  }

  // A conversation, captured through a proxy.
  const sent = { client: [], server: [] };
  const proxy = NodeNet.createServer((down) => {
    const up = NodeNet.connect(server.address().port, "127.0.0.1");
    down.on("data", (data) => {
      sent.client.push(data);
      up.write(data);
    });
    up.on("data", (data) => {
      sent.server.push(data);
      down.write(data);
    });
    down.on("close", () => up.end());
    up.on("close", () => down.end());
  });
  await new Promise((done) => proxy.listen(0, "127.0.0.1", done));
  const messages = [
    '{"_tag":"Request","id":0,"tag":"echo","payload":{"text":"hello hello hello"},"headers":[]}',
    '{"_tag":"Request","id":1,"tag":"echo","payload":{"text":"hello hello hello"},"headers":[]}',
    "",
    "é€😀".repeat(3000),
    NodeCrypto.createHash("sha512").update("noise").digest("base64").repeat(2),
    Array.from({ length: 1200 }, (_, i) =>
      NodeCrypto.createHash("sha256").update(String(i)).digest("base64"),
    ).join(""),
    '{"_tag":"Ping"}',
  ];
  server.once("connection", (socket) => socket.on("message", (data) => socket.send(String(data))));
  await new Promise((resolve) => {
    const socket = new WS(`ws://127.0.0.1:${proxy.address().port}/`);
    let received = 0;
    socket.on("open", () => {
      for (const message of messages) socket.send(message);
    });
    socket.on("message", () => {
      received += 1;
      if (received === messages.length) socket.close(1000, "done");
    });
    socket.on("close", () => resolve());
  });
  await new Promise((done) => setTimeout(done, 100));
  save("deflate.json", {
    answers,
    messages,
    client: Buffer.concat(sent.client).toString("base64"),
    server: Buffer.concat(sent.server).toString("base64"),
  });
  proxy.close();
  server.close();
}
