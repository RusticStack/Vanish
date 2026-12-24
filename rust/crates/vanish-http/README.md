# vanish-http

The door of the server: where it listens, who gets in, the limits on what they send, the upgrade
into `vanish-rpc`, and the stored secrets. There is no sign-in (see "No sign-in, Tailscale only"
in the port decisions).

## Who gets in

- A server reached over SSH (Unix only, `Server::bind_socket`) listens on one Unix socket and
  nowhere else: `0600`, so that other accounts of a shared machine cannot connect. Who does counts
  as this PC; the `Host`, `Origin` and app header checks below are the same. A socket file is
  replaced only when nobody listens on it (`<path>.lock` settles two starts at once) and is removed
  by `shutdown`, which the server program must call when told to end.
- Otherwise the server listens on 127.0.0.1 and on this PC's Tailscale addresses, nowhere else. It follows
  Tailscale starting, stopping and changing address by the operating system's address notices
  (`netwatcher`), and asks `tailscale status` a few times after each. Nothing runs otherwise.
- A development build leaves Tailscale alone, as if it were not installed, unless `VANISH_TAILNET=1`
  (`vanish-tailnet`).
- From 127.0.0.1 or this PC's own Tailscale address: accepted. Any program on this PC can use the
  server, agents' commands included.
- From another device: only if `tailscale whois --json` says it has this PC's Tailscale user and no
  tags. An answer is reused for 30 s. No answer means no.
- Every request: exactly one `Host`, naming the listener; no `Origin` but the server's own; and the
  header `x-vanish-app` (any value). Clients, and the MCP settings written for agents, must send it.
  Only GET and HEAD below `/api/assets/` go without the header, because image and video views
  cannot add one; the signature in that address, which `vanish-workspace` checks, stands in for it. So
  does POST to `/api/hooks/<id>/<secret>`: whoever calls a webhook knows nothing of the header. The
  app compares the secret and slows down who tries wrong ones.

Refusals are 403 with `{ "code", "message" }`, the message in plain words.

## Using it

`Server::bind(app, ServerOptions { port, tailscale: Arc::new(Cli::new()?), limits })`. The `App`
gives the environment descriptor, the RPC service and every other route. `secrets::SecretStore`
and `settings_secrets` hold provider keys and other secrets: one file each, `0600` in a `0700`
folder on Linux, the user profile's access list on Windows, as before.

The `ts-client` feature is for tests only: it tells today's TypeScript client that it is signed in
and drops the `x-vanish-app` requirement.

## Replaces

`http.ts` and the listening parts of `server.ts` (apps/server/src), `auth/ServerSecretStore.ts`,
`settingsSecrets.ts`, `mcpServerSecrets.ts`. The rest of `auth/` and `startupAccess.ts` have no
successor.

## Missing

- Response compression, a "still starting" 503, serving files (the helpers for conditional
  requests are here).
- On Linux only run in WSL (static musl build). Real address changes and a real stop of Tailscale were not tried; tests use
  a stand-in.
- A forwarder on this PC to the port (`tailscale serve --tcp`, an SSH forward) makes its users
  look local. A web proxy that keeps the `Host` name is refused.

## Proof

`cargo test`; `cargo test --features ts-client` (needs Node and the repository's `node_modules`);
`VANISH_TAILNET=1 cargo test -- --ignored installed` asks the installed Tailscale, read-only. The socket tests run on
Linux; `--test socket -- --ignored` as root shows that another account cannot connect.
