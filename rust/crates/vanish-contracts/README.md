# vanish-contracts

The wire contracts as serde types. The JSON is the JSON of the TypeScript codecs: decoding
applies the same trimming, defaults, limits, "absent / null" and unknown-variant rules.

## What is here

- `src/generated/`: the data types, one module per TypeScript file, plus `Method` (every RPC with
  its input, output, stream and error types and its scope). Generated once from the Effect schemas
  and maintained by hand from now on.
- `src/hand.rs`, `custom.rs`, `check.rs`, `de.rs`, `macros.rs`: shapes and rules that are not regular.
- `required_scopes(method, payload)`: the scopes a call needs, including the payload-dependent ones.
- `canonical_json_digest`, `ServerConfig::snapshot_digest`, sparse server settings, and the compact
  shell / record id table wire forms (applied by the types' own serde impls).
- `messages.rs`: the text of every error, as `Display`.

Read JSON with `vanish_contracts::json::from_str` when it may hold lone UTF-16 surrogates.

## Differences from the original

- Not ported: dropped features (issue trackers, home widgets, `ipc.ts`, Claude reset credits,
  CLIProxyAPI usage sources) and the helper functions of the contracts that servers do not need.
  Usage limit sources therefore have no accounts and only the `http` kind.
- Legacy inputs no longer read: boolean `confirmQuit`, string writing style, lucide + monogram icon.
- A lone surrogate becomes U+FFFD. Struct fields may also be given as a JSON array (serde).
- Dates are read from ISO 8601 forms only. Integers written as `5.0` are rejected.
- Some rejection messages are worded differently.

## For the server

- A provider sign-out prompt additionally needs `providers:manage`; `required_scopes` cannot see it.
- Keybinding defaults and their digest belong to whoever ports `packages/shared/src/keybindings.ts`.

## Tests

`tests/fixtures` comes from the TypeScript codecs: `codec.jsonl.gz` (`{type, input, output | error}`;
read it with `gzip -dc`), `registry.rs` (the types it names) and `extra.json` (digests, sparse
settings, scopes).

## Replaces

`packages/contracts/src/*.ts` except `ipc.ts`, `homeWidget.ts` and the issue tracker contracts.
