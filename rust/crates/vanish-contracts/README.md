# vanish-contracts

The wire contracts as serde types. The JSON is the JSON of the TypeScript codecs: decoding
applies the same trimming, defaults, limits, "absent / null" and unknown-variant rules.

## What is here

- `src/generated/`: the data types, one module per TypeScript file, plus `Method` (every RPC
  with its input, output, stream and error types; `methods::*` implement `Rpc`). Generated once
  from the Effect schemas and maintained by hand from now on.
- `src/hand.rs`, `custom.rs`, `check.rs`, `de.rs`, `macros.rs`, `types.rs`: shapes and rules that
  are not regular.
- `canonical_json_digest`, `ServerConfig::snapshot_digest`, sparse server settings, and the compact
  shell / record id table wire forms (applied by the types' own serde impls).
- `messages.rs`: the text of every error, as `Display`.

Read JSON with `vanish_contracts::json::from_str` when it may hold lone UTF-16 surrogates.

## No sign-in

Methods carry no scope, and the types that only served pairing, sessions, scopes, access links
and sign-in errors are gone. The cargo feature `legacy-client` adds the few today's TypeScript
client needs to connect as a test client (the auth descriptor in the server config, session state,
token exchange, WebSocket ticket). A server that serves that client must enable it.

## Differences from the original

- Not ported: dropped features (Linear and Jira, home widgets, Claude reset credits, CLIProxyAPI
  usage sources), the desktop shell's IPC contract (`ipc.ts`, except the desktop update state) and
  the contract helper functions a server does not need. Usage limit sources therefore have no
  accounts and only the `http` kind. GitHub issues are here.
- SSH servers (see DECISIONS.md) have no types here: today's are in `ipc.ts`.
- Legacy inputs are not read: boolean `confirmQuit`, string writing style, lucide + monogram icon.
- Non-finite numbers (`"NaN"`, `"Infinity"`) are written as today but not read.
- Dates are read from ISO 8601 forms only. Integers written as `5.0` are rejected.
- A lone surrogate becomes U+FFFD. A struct may also be given as a JSON array (serde).
- A record key that does not match its pattern is dropped only if its value has the right type.
- A `null` inside a forward compatible optional value reads as absent; the original drops the value.
- Some rejection messages are worded differently.

Keybinding defaults and their digest (`packages/shared/src/keybindings.ts`) are not here.

## Tests

`tests/fixtures` comes from the TypeScript codecs: `codec.jsonl.gz` (lines
`{"t": type, "i": input, "o": output}` or `"e": 1` for a rejection; read it with `gzip -dc`),
`registry.rs` (the types it names) and `extra.json` (digests and sparse settings). The listed
differences are left out of the corpus.

## Replaces

`packages/contracts/src/*.ts` except `ipc.ts` and `homeWidget.ts`, and the canonical JSON digest
of `packages/shared`.
