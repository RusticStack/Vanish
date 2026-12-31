# vanish-http

The door of the server: where it listens, who gets in, the limits on what they send, the upgrade
into `vanish-rpc`, and the stored secrets. There is no sign-in: who gets in is decided by where a
request comes from.

## Who gets in

- A server reached over SSH (Unix only, `Server::bind_socket`) listens on one Unix socket and
  nowhere else: `0600`, so that other accounts of a shared machine cannot connect. Who does counts
  as this PC; the `Host`, `Origin` and app header checks below are the same. A socket file is
  replaced only when nobody listens on it (`<path>.lock` settles two starts at once) and is removed
  by `shutdown`, which the server program must call when told to end.
- Otherwise the server listens on 127.0.0.1 and on this PC's Tailscale addresses, nowhere else. It
  follows Tailscale starting, stopping and changing address by the operating system's address
  notices (`netwatcher`), and asks `tailscale status` a few times after each. Nothing runs
  otherwise. While settling, each open Tailscale listener announces its port by UDP to the owner's
  online, untagged Android devices on port 8264. This is only a discovery hint. The phone asks for
  the environment through the same HTTP checks as a manually entered address.
- A development build and any build with `VANISH_REPLAY=1` leave Tailscale alone, as if it were not
  installed, unless `VANISH_TAILNET=1` (`vanish-tailnet`).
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
folder on Linux, the user profile's access list on Windows.

## Missing

- Response compression, and a "still starting" 503.
- A forwarder on this PC to the port (`tailscale serve --tcp`, an SSH forward) makes its users
  look local. A web proxy that keeps the `Host` name is refused.

## Proof

`cargo test`; `VANISH_TAILNET=1 cargo test -- --ignored installed` asks the installed Tailscale,
read-only. The socket tests run on Linux; `--test socket -- --ignored` as root shows that another
account cannot connect.
