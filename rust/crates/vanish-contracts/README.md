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

## Build cost

Structs derive `Read` (`../vanish-contracts-derive`) instead of serde's `Deserialize`, which was
most of the 4 GB this crate took to compile. It reads an object, never an array, and knows the
`#[serde]` attributes used here; a struct that needs another derives `Deserialize`. A type that
would repeat another is an alias of it.

## No sign-in

Methods carry no scope, and the types that only served pairing, sessions, scopes, access links
and sign-in errors are gone. The cargo feature `legacy-client` adds the few today's TypeScript
client needs to connect as a test client (the auth descriptor in the server config, session state,
token exchange, WebSocket ticket). A server that serves that client must enable it, and any server
writes `auth` when `LEGACY_CLIENT` is true: this crate's tests turn the feature on for a whole
`--workspace` build.

## Differences from the original

- Not ported: dropped features (Linear and Jira, home widgets, Claude reset credits, CLIProxyAPI
  usage sources), the desktop shell's IPC contract (`ipc.ts`, except the desktop update state) and
  the contract helper functions a server does not need. Usage limit sources therefore have no
  accounts and only the `http` kind.
- GitHub is only the small part: no methods, types or settings of the pull request and issue pages,
  no thread issue links, no publishing and no sign-in to a source control host. Pull request links,
  watches and a chat's pull request state are here. The `thread.issue-synced` event type stays, so
  that recorded events still read.
- New: `ThreadLinkedPullRequest.snapshot`, the state of the pull request of a chat's branch. Absent
  in rows of the TypeScript server and for a linked one, whose state is in `pullRequests`.
- New: `settingsFileFailure` in `ServerConfig` and in `settingsUpdated`: the server cannot read its
  settings file, runs on defaults and saves no setting.
- Also gone: peer link methods and types that carry link tokens or access levels, simulator hosts
  over SSH and the preview tunnel setting.
- SSH servers (see DECISIONS.md) have no types here: today's are in `ipc.ts`.
- Legacy inputs are not read: boolean `confirmQuit`, string writing style, lucide + monogram icon.
- Non-finite numbers (`"NaN"`, `"Infinity"`) are written as today but not read.
- Dates are read from ISO 8601 forms only. Integers written as `5.0` are rejected.
- A lone surrogate becomes U+FFFD.
- A record key that does not match its pattern is dropped only if its value has the right type.
- A `null` inside a forward compatible optional value reads as absent; the original drops the value.
- Some rejection messages are worded differently.

Keybinding defaults and their digest (`packages/shared/src/keybindings.ts`) are not here.

## Tests

`tests/fixtures` comes from the TypeScript codecs: `codec.jsonl.gz` (lines
`{"t": type, "i": input, "o": output}` or `"e": 1` for a rejection; read it with `gzip -dc`),
`registry.rs` (the types it names) and `extra.json` (digests and sparse settings). The listed
differences are left out of the corpus. The removed settings, thread members and commands were
taken out of a copy of the schemas first, so the digests are those of the TypeScript without them.

## Replaces

`packages/contracts/src/*.ts` except `ipc.ts` and `homeWidget.ts`, and the canonical JSON digest
of `packages/shared`.
