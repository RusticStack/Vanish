# vanish-rpc

The WebSocket RPC protocol of the server and its clients, in JSON envelopes (those of Effect RPC).
Payloads stay encoded JSON; the crate knows no contract types.

## What it covers

- **Envelopes:** `Request`, `Ack`, `Interrupt`, `Ping`, `Eof`; `Chunk`, `Exit` (`Fail`, `Die`,
  `Interrupt` causes), `Pong`, `Defect`; batched frames; the server's answers to bad input.
- **Flow control:** the ack window (`ackWindow=1..4`), eight chunks for batched and pipelined
  streams, and the adaptive byte window of terminal streams (`Pacing`).
- **Transport:** its own RFC 6455 framing with `permessage-deflate` (no maintained crate without a
  C toolchain or copyleft did it), 48 KiB frame parts, heartbeat, ping and timeout rules, close
  codes.
- **Heartbeat:** a client may ask with `heartbeatSeconds` for none (0) or up to 30 minutes, for a
  connection that must not wake a phone; the default is 20 seconds.
- **Server:** `Service`, `serve`, `ServeOptions::from_query`, and `ws::accept` /
  `ws::Upgrade::accept` + `ws::WebSocket::server` behind an HTTP stack.
- **Client:** `Client` for Windows, Linux and Android; `PingGroup` shares radio wake-ups.

## What is not here

- The HTTP side: who may connect, the protocol-version 426, advertising `wsAckWindow: 4`.
- TLS: give `Client::connect_over` a connected TLS stream for `wss://`.
- Terminal output coalescing (`terminalOutputStream`) belongs to the terminal code.
- Reconnecting and backoff belong to the connection supervisor; a `Client` is one socket.
- Notification (`discard`) requests; trace fields are ignored.

At most 4096 requests run at once per connection. Heartbeats and pongs are sent uncompressed, and an
idle connection's compressor is freed.

## Tests

`tests/fixtures` holds recorded exchanges; `tests/replay.rs` plays both sides against them, and
`tests/live.rs` runs the client against the server over a real socket.

## Measured

`cargo run --release --example measure`, Windows 11, i7-13700KF, other builds running, 1000
loopback connections, private memory of the server per connection, this crate's client:

| KiB per connection      | deflate | plain |
| ----------------------- | ------- | ----- |
| connected               | 15.7    | 15.6  |
| just after a request    | 437     | 18.8  |
| idle 27 s, still pinged | 68.5    | 18.8  |

| Small values per second | deflate | plain  |
| ----------------------- | ------- | ------ |
| one per chunk           | 44 k    | 61 k   |
| 64 per chunk            | 815 k   | 1.26 M |
