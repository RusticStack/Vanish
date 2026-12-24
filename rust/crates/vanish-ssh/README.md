# vanish-ssh

SSH servers as machines where projects and agents run, over the system's own `ssh`. No key file is
read and nothing is stored. How to use it: [API.md](API.md).

Hosts are often shared, and there is no sign-in: the server started here therefore listens on no
port, only on the Unix socket `~/.vanish/ssh/server.sock` (`0600`, folder `0700`), and the tunnel
ends there. It never falls back to a port.

## What it covers

| Module | Contents |
| --- | --- |
| `discover` | Hosts of `~/.ssh/config` (with `Include`) and `known_hosts` |
| `target` | A host as typed, saved and shown |
| `ssh`, `process` | Running `ssh`: options, deadlines, output caps, no process left behind |
| `error` | Why it failed, in words for the person |
| `askpass` | Passing ssh's questions to the person; only passwords and passphrases are remembered |
| `remote` | Platform, install and update (Linux x64 and arm64, one file, checked by hash; once a new version runs, the old ones go; an older server ends first, as soon as no agent works), what Claude needs, start, stop, remove |
| `tunnel` | Local `127.0.0.1` port to the server's socket, reconnect with backoff (1 s doubling to 60 s), one `ssh` per server |
| `wsl`, `relay` | WSL distributions of this computer: `wsl.exe` in the place of `ssh`, one process that carries the connections to the socket |
| `servers` | What the app calls |

The server is installed in `~/.vanish/server/versions/<version>/`; socket, pid, lock and log are in
`~/.vanish/ssh/`; its data is `~/.vanish`. The host needs `sh awk cat flock grep head id nohup sed
sha256sum sleep tr`. Its SSH server must allow forwarding to Unix sockets
(`AllowStreamLocalForwarding`, the default), and the socket's path must fit in 107 bytes.

A server somebody started there by hand is used on its `127.0.0.1` port: other accounts of that
host can reach it.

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
