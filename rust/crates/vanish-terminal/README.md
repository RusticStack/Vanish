# vanish-terminal

Terminals and the process trees behind them.

## Covers

- `TerminalManager`: open, attach, write (split pastes, query replies, held long lines),
  resize (smallest attached viewer), clear, restart, close, close idle, close on settle, metadata,
  exit states, eviction of old sessions, history on disk restored after a restart.
- ConPTY on Windows (`windows-sys`), `pty-process` on Linux. `PtySpawner` is the one seam.
- `process`: `run` (bounded output, timeout, tree kill), `ProcessTree` (job object or process
  group), the process table and Linux agent supervision. A persistent systemd user manager
  owns each agent scope. Elsewhere, including standalone SSH sessions, a subreaper per
  launch ends detached children too. A server crash closes each launch’s control file.
  A new server can request cleanup using the same files without looking up old PIDs.

The server owns the wiring: build `Options`, give a `Host` for folder recovery, workspace
leases and port discovery, and call `shutdown`. The `terminal.attach`
handler answers `Pacing::Bytes` and sends each `OutputStream::next` batch with one `Sink::send`;
the stream coalesces and bounds what waits. A cancelled `open` still finishes; project setup
scripts use `open_closing_on_cancel`.

Port discovery, opening editors and the resource monitor are in `vanish-machine`.

## Good to know

- Windows: on close, a program with its own console close handler gets up to about 5 s. GUI and
  detached programs stay, also after a server crash.
- A quiet shell is checked every 30 seconds, a steady command every five. Input or output
  restores the one-second cadence. An incomplete fresh check keeps the terminal open.
- A write waits while the program is not reading its input, instead of buffering without bound.
- Spawn failures name the adapter `conpty` or `pty`.

## Proof

`tests/fixtures` holds recordings of the sanitizer, history limits, restored history and unfinished
sequences; `src/parity.rs` compares. `tests/` runs the service on a fake PTY and on the
real one. `examples/measure_terminal.rs` measures memory and CPU.
