# vanish-contracts

The wire contracts between Vanish clients and servers, as serde types. Decoding applies the wire's
trimming, defaults, limits, "absent / null" and unknown-variant rules.

## What is here

- `src/generated/`: the data types, one module per area, plus `Method` (every RPC with its input,
  output, stream and error types; `methods::*` implement `Rpc`). Generated once, maintained by hand
  since.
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

## Decisions

- There is no sign-in: methods carry no scope, and there are no types for pairing, sessions, access
  links or sign-in errors.
- Usage limit sources have no accounts and only the `http` kind.
- Of GitHub there are pull request links, watches and a chat's pull request state, and nothing for
  pull request or issue pages, publishing or a sign-in. The `thread.issue-synced` event type stays,
  so that recorded events still read.
- `ThreadLinkedPullRequest.snapshot` is the state of the pull request of a chat's branch. It is
  absent for a linked one, whose state is in `pullRequests`.
- SSH servers have no types here: the app keeps them, with the types of `vanish-ssh`.
- Keybinding defaults and their digest are in `vanish-settings`.

## Differences from the original

The recordings leave these out:

- Older forms are not read: boolean `confirmQuit`, string writing style, lucide + monogram icon.
- Non-finite numbers (`"NaN"`, `"Infinity"`) are written but not read.
- `settingsFileFailure` in `ServerConfig` and in `settingsUpdated`: the server cannot read its settings
  file, runs on defaults and saves no setting.
- Dates are read from ISO 8601 forms only. Integers written as `5.0` are rejected.
- A lone surrogate becomes U+FFFD.
- A record key that does not match its pattern is dropped only if its value has the right type.
- A `null` inside a forward compatible optional value reads as absent; the original drops the value.
- Some rejection messages are worded differently.

## Tests

`tests/fixtures` was recorded from the original's codecs: `codec.jsonl.gz` (lines
`{"t": type, "i": input, "o": output}` or `"e": 1` for a rejection; read it with `gzip -dc`),
`registry.rs` (the types it names) and `extra.json` (digests and sparse settings, without the
settings Vanish does not have).
