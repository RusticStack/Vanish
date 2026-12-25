# vanish-ssh

SSH servers as machines where projects and agents run, over the system's own `ssh`. No key file is
read and nothing is stored.

Hosts are often shared, and there is no sign-in: the server started here therefore listens on no
port, only on the Unix socket `~/.vanish/ssh/server.sock` (`0600`, folder `0700`), and the tunnel
ends there. It never falls back to a port.

## On the host

Linux, x64 and arm64: one file, checked by hash. Once a new version runs, the old ones go; an older
server ends first, as soon as no agent works.

The server is installed in `~/.vanish/server/versions/<version>/`; socket, pid, lock and log are in
`~/.vanish/ssh/`; its data is `~/.vanish`. The host needs `sh awk cat flock grep head id nohup sed
sha256sum sleep tr`. Its SSH server must allow forwarding to Unix sockets
(`AllowStreamLocalForwarding`, the default), and the socket's path must fit in 107 bytes.

A server somebody started there by hand is used on its `127.0.0.1` port: other accounts of that
host can reach it.

## WSL distributions

A distribution is reached through `wsl.exe -d <name> --exec` as its default user, without ssh,
password or host key. The same scripts install and start the server there. Instead of `ssh -L`, one
`wsl.exe` runs `vanish relay` and carries all connections over its two pipes, so no port is open in
the network that all distributions share. WSL keeps a distribution, and its memory, for as long as
the server in it runs, also without a connection.

## What the caller does

- An `SshTarget` holds no key file and no password: ssh takes them from the user's config and agent.
- The local port stays the same across reconnects. Save it and give it back with
  `SshServers::prefer_port`, so that saved addresses stay valid.
- `claude.tar.zst` beside a server program (made by `vanish-claude/worker/ship.mjs`) is what Claude
  needs there. `connect` never sends it: call `ensure_claude` when the connected server has a Claude
  account whose program is installed, and have the server look at its accounts again afterwards.
- `Askpass::program` is any executable that calls `askpass::run_if_requested` first in `main`: the
  app's own, or `vanish-ssh-askpass` of this crate. Questions about host keys are never answered.

## What the server binary must accept

`--version` (exit 0), `install-claude <sha256>` (unpacks the archive on standard input to `claude/` beside
the program), `relay <socket or port>` (only used in WSL: prints `@vanish-tunnel`, then the frames of
`src/relay.rs` on standard input and output), and `serve --socket <path> --base-dir <dir>`: listen on that Unix socket only
(`vanish_http::Server::bind_socket`), and on `SIGTERM` shut the server down, which removes the file.
A server started by hand on a port is found through `<dir>/userdata/server-runtime.json` (`pid`,
`port`, `serverVersion`), as vanish-settings writes it.

## Not here

- The Linux server binary: its path is an input, and the tests use a stand-in.
- Saved servers, and calling `resumed()` after system sleep and `close_all()` on quit:
  `vanish-machines`.
- Checking that the server found is the one expected (its environment id): the caller's.

## Missing

- `test` does not try the forward, so an SSH server that forbids it is told at `connect`.

## Decisions

- Quitting closes tunnels and leaves the remote server running; only Stop and Remove end it. In a WSL
  distribution the app stops it when it quits and nothing works there, so that WSL gives its memory back.
- One server per account on a host (one data folder), not one per alias.
- The server is sent from this computer; the host downloads nothing and needs no Node.
- No pairing token or sign-in.
- The password prompt shows ssh's own question, so a second factor can be answered too. One-time
  codes are not remembered and there is no shared-connection fallback: every `ssh` run that needs a
  code asks for it, reconnects included.

## Tests

- `cargo test -p vanish-ssh`: comparison with recorded answers (`tests/fixtures/parity.json`), and a fake `ssh` for the flows and failures.
- `VANISH_SERVER_BIN=…/vanish cargo test -p vanish-ssh --test real_server -- --ignored --nocapture` on
  Linux: the system's `ssh` and `sshd` with throwaway keys, and the real server.
- `VANISH_TEST_DISTRIBUTION=… VANISH_SERVER_BIN=…/linux-x64/vanish cargo test -p vanish-ssh --test real_wsl -- --ignored --nocapture`
  on Windows: the real server in a WSL distribution that is there for such tests.
- `cargo test -p vanish-ssh --release --test real_ssh -- --ignored --nocapture`: the system's `ssh`
  against an OpenSSH server that `tests/wsl/sshd.sh` runs in WSL on `127.0.0.1` with throwaway keys
  and two throwaway accounts, and removes afterwards. Needs root in the default distribution and
  `python3`. Set `VANISH_TEST_SSH` to try another client.
