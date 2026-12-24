# vanish-ssh API

SSH servers as machines where projects and agents run. Everything goes through the system's own
`ssh` program with the user's config, keys, agent and known hosts. Requires a tokio runtime.

## Hosts (settings screen, vanish-orca)

```rust
discover_hosts(home: &Path) -> Result<Vec<DiscoveredHost>, DiscoveryError>   // ssh config + known_hosts, sorted
SshTarget { alias, hostname, username: Option<String>, port: Option<u16> }    // serde camelCase
DiscoveredHost { target (flattened), source: "ssh-config" | "known-hosts" }
SshTarget::parse(host, username, port) -> Result<SshTarget, TargetError>      // the "add by hand" fields
target.to_string()   // user@host:port, for display
target.key()         // identity of a saved server: alias (or host), user, port
```

vanish-orca: build an `SshTarget` per imported host (`parse` for typed values). Orca's key file
paths and passwords are not carried: ssh takes them from the user's config and agent.

## Servers

```rust
let servers = SshServers::new(SshOptions { askpass: Some(Askpass { program, prompts }), ..Default::default() },
                              ServerInstall { binaries: ServerBinaries { version, linux_x64, linux_arm64 }, launcher_id });

servers.resolve(alias) -> SshTarget                 // what ssh -G says, for display
servers.test(&target) -> Result<Probe, SshError>    // platform and what runs there; changes nothing
servers.connect(&target) -> Result<Connection, SshError>   // install/update, start, tunnel; reuses a live one
servers.ensure_claude(&target, sending) -> Result<ClaudeFiles, SshError>   // Node.js and Claude's worker, 30 MB
servers.disconnect(&target)                         // closes the tunnel; the server keeps running
servers.stop(&target) -> Result<Stopped, SshError>  // closes the tunnel and stops the server
servers.remove(&target) -> Result<Stopped, SshError> // stop, then delete the installed server (data stays)
servers.close_all()                                 // on quit
```

`linux_x64` and `linux_arm64` are the paths of the server programs; `claude.tar.zst` beside one of them
(made by `vanish-claude/worker/ship.mjs`) is what Claude needs there. `connect` never sends it. Call
`ensure_claude` when the connected server has a Claude account whose program is installed, and have
the server look at its accounts again after `Sent`.

`Connection` (cheap to clone):

- `local_port()`, `http_base_url()`, `ws_base_url()`: `127.0.0.1`, the same port across reconnects.
  Persist the port and pass it back with `SshServers::prefer_port` to keep saved URLs valid.
- `state() -> watch::Receiver<TunnelState>`: `Connected(RemoteServer)`, `Reconnecting { attempt, error }`,
  `Failed(error)` (needs the person: call `connect` again), `Closed`.
- `check()`: call when the app's socket cannot connect. `resumed()`: call after system sleep.

`RemoteServer { endpoint, version }`, `endpoint` being `Socket(path)` for a server started over SSH
(`managed()`) and `Port(port)` for one somebody else started on that machine, which is used, never
replaced or stopped.

The client still has to read the environment descriptor through the tunnel and check the
environment id ("That host reaches X, a different machine"). No sign-in, no token.

## Passwords and passphrases

`Askpass::program` is any executable that calls `vanish_ssh::askpass::run_if_requested()` first in
`main` (the app's own executable, or the `vanish-ssh-askpass` binary of this crate). Each question ssh
asks arrives on the `prompts` receiver as a `PasswordPrompt { destination, prompt, .. }`:
`answer(secret)`, or drop it to cancel; `abandoned().await` resolves when the question is no longer
wanted. Answers to questions that say "password" or "passphrase" (not "one-time") are kept in memory
while the connection lives, so a reconnect does not ask again; every other answer, such as a one-time
code, is asked for each time. Host key questions are never answered.

## Errors

`SshError` variants are the reason (host key unknown or changed, sign-in refused or cancelled, unknown
host, unreachable, unsupported platform, forwarding refused, ...); `Display` is the text for the person.
`is_permanent()` says whether retrying alone can help.

## What the server binary must accept

`--version` (exit 0), `install-claude <sha256>` (unpacks the archive on standard input to `claude/` beside
the program), and `serve --socket <path> --base-dir <dir>`: listen on that Unix socket only
(`vanish_http::Server::bind_socket`), and on `SIGTERM` shut the server down, which removes the file.
A server started by hand on a port is found through `<dir>/userdata/server-runtime.json` (`pid`,
`port`, `serverVersion`), as vanish-settings writes it.
