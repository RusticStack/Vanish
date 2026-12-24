# vanish-rpc

The WebSocket RPC protocol of the server and its clients, wire-compatible with the TypeScript
implementation: Effect RPC in JSON envelopes. Payloads stay encoded JSON; the crate knows no
contract types.

## What it covers

- **Envelopes:** `Request`, `Ack`, `Interrupt`, `Ping`, `Eof`; `Chunk`, `Exit` (`Fail`, `Die`,
  `Interrupt` causes), `Pong`, `Defect`; batched frames; the server's answers to bad input.
- **Flow control:** the ack window (`ackWindow=1..4`), eight chunks for batched and pipelined
  streams, and the adaptive byte window of terminal streams (`Pacing`).
- **Transport:** its own RFC 6455 framing with `permessage-deflate` (no maintained crate without a
  C toolchain or copyleft did it), 48 KiB frame parts, heartbeat, ping and timeout rules, close
  codes.
- **Heartbeat:** a client may ask with `heartbeatSeconds` for none (0) or up to 30 minutes, for a
  connection that must not wake a phone; the default is the TypeScript server's 20 seconds.
- **Server:** `Service`, `serve`, `ServeOptions::from_query`, and `ws::accept` /
  `ws::Upgrade::accept` + `ws::WebSocket::server` behind an HTTP stack.
- **Client:** `Client` for Windows, Linux and Android; `PingGroup` shares radio wake-ups.

## What it replaces

- `packages/shared/src/socketFrameParts.ts`, `socketHeartbeat.ts`
- `apps/server/src/terminal/OutputProtocol.ts` (`withOutputWindow` only)
- The transport in `apps/server/src/ws.ts` and `server.ts` (`perMessageDeflate`)
- The socket, ping and ack rules of `packages/client-runtime/src/rpc/session.ts` and `protocol.ts`
- Effect's `RpcServer`, `RpcClient` and JSON `RpcSerialization`

## What is missing or differs

- The HTTP side: authentication, the protocol-version 426, turning compression off for
  desktop-bootstrap sessions (pass `Compression::Off`), advertising `wsAckWindow: 4`.
- TLS: give `Client::connect_over` a connected TLS stream for `wss://`.
- Terminal output coalescing (`terminalOutputStream`) belongs to the terminal code.
- Reconnecting and backoff belong to the connection supervisor; a `Client` is one socket.
- Notification (`discard`) requests and trace fields: the current client sends none of the former,
  and the latter are ignored.
- New: at most 4096 requests run at once per connection.
- `Interrupt` causes carry fiber id 0; a JSON parse defect has a different message than V8's.
- Heartbeats and pongs are sent uncompressed, and an idle connection's compressor is freed.

## Tests

`cargo test` needs no Node: fixtures in `tests/fixtures` are exchanges recorded from the
TypeScript code (`node tests/peer/peer.mjs record tests/fixtures`). Live conformance in both
directions: `cargo test --test conformance -- --ignored` (Node 26 and the repo's
`node_modules`; `VANISH_REPO` names the repo if the crate was copied elsewhere).

## Measured

`cargo run --release --example measure`, Windows 11, i7-13700KF, other builds running, 1000
loopback connections, private memory of the server per connection, this crate's client:

| KiB per connection      | Rust, deflate | Rust, plain | TypeScript, deflate | TypeScript, plain |
| ----------------------- | ------------- | ----------- | ------------------- | ----------------- |
| connected               | 15.7          | 15.6        | 155                 | 41                |
| just after a request    | 437           | 18.8        | 420                 | 59                |
| idle 27 s, still pinged | 68.5          | 18.8        | 383                 | (10, after GC)    |

| Small values per second | Rust, deflate | Rust, plain | TypeScript, deflate | TypeScript, plain |
| ----------------------- | ------------- | ----------- | ------------------- | ----------------- |
| one per chunk           | 44 k          | 61 k        | 14 k                | 54 k              |
| 64 per chunk            | 815 k         | 1.26 M      | 541 k               | 808 k             |
