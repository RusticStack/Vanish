# vanish-terminal

Terminals and the process trees behind them.

## Covers

- `TerminalManager`: open, attach, observe, write (split pastes, query replies, held long lines),
  resize (smallest attached viewer), clear, restart, close, close idle, close on settle, metadata,
  exit states, eviction of old sessions, history on disk restored after a restart.
- ConPTY on Windows (`windows-sys`), `pty-process` on Linux. `PtySpawner` is the one seam.
- `process`: `run` (bounded output, timeout, tree kill), `ProcessTree` (job object or process
  group), the process table, and on Linux the systemd agent scopes and the records that let a new
  server end providers a crashed one left.

The server owns the wiring: build `Options`, give a `Host` for folder recovery, workspace
leases, provider environments and port discovery, and call `shutdown`. The `terminalAttach` and
`terminalObserve` handlers answer `Pacing::Bytes` and send each `OutputStream::next` batch with
one `Sink::send`; the stream coalesces and bounds what waits. A cancelled `open` still finishes;
project setup scripts use `open_closing_on_cancel`.

`types` and `TerminalError` stand in for `vanish-contracts`.

## Missing

- The script that opens `$BROWSER` links in the app (`Options::browser_command` takes it).
- Resolving a provider instance's environment (`Host::provider_environment`).

Port discovery, opening editors and the resource monitor are in `vanish-machine`.

## Good to know

- Windows: on close, a program with its own console close handler gets up to about 5 s. GUI and
  detached programs stay, also after a server crash.
- A write waits while the program is not reading its input, instead of buffering without bound.
- Spawn failures name the adapter `conpty` or `pty`.

## Proof

`tests/fixtures` holds recordings of the sanitizer, history limits, restored history and unfinished
sequences; `src/parity.rs` compares. `tests/` runs the service on a fake PTY and on the
real one. `examples/measure.rs` measures memory and CPU.
