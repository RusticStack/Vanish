# vanish-contracts

The wire contracts between Vanish clients and servers, as serde types. Decoding applies the wire's
trimming, defaults, limits, "absent / null" and unknown-variant rules.

## What is here

- `src/generated/`: the data types, one module per area, plus `Method` (every RPC with its input,
  output, stream and error types; `methods::*` implement `Rpc`). Generated once, maintained by hand
  since.
- `src/hand.rs`, `custom.rs`, `check.rs`, `de.rs`, `macros.rs`, `types.rs`: shapes and rules that
  are not regular.
- `canonical_json_digest`, and the compact shell / record id table wire forms (applied by the types'
  own serde impls).
- `messages.rs`: the text of every error, as `Display`.

Read JSON with `vanish_contracts::json::from_str` when it may hold lone UTF-16 surrogates.

## Live agent sessions

Clients request `agentSessions` on `subscribeServerConfig`. Servers advertising that capability
send an initial `agentSessionsUpdated` list and replace it on change. A missing list leaves the
state unknown. Discard it on disconnect or when the subscription ends. One session ID can be
shared, so match the chat and provider thread too. `orchestration.releaseSession` names all
three plus the completed run the user saw. The result distinguishes release, changed state,
work still in progress and an unconfirmed close.

## Build cost

Structs derive `Read` (`../vanish-contracts-derive`) instead of serde's `Deserialize`, which was
most of the 4 GB this crate took to compile. It reads an object, never an array, and knows the
`#[serde]` attributes used here; a struct that needs another derives `Deserialize`. A type that
would repeat another is an alias of it.

## Decisions

- There is no sign-in: methods carry no scope, and there are no types for pairing, sessions, access
  links or sign-in errors.
- `pull::PullPage` reads GitHub `/pull/N` and Gitea `/pulls/N` links for chats and watches.
  Keep the Gitea instance's scheme, port and base path when building a URL with `pull::page_url`.
  Parsing a link gives no permission to contact its site.
- `ThreadLinkedPullRequest.snapshot` is the state of the pull request of a chat's branch. It is
  absent for a linked one, whose state is in `pullRequests`. Open Gitea snapshots can include
  `headSha` so that a branch list can keep checks for that commit. Older snapshots omit it.
- SSH servers have no types here: the app keeps them, with the types of `vanish-ssh`.
- Keybinding defaults are in `vanish-settings`.
- `thread.settle` and `thread.snooze` accept `expectedLatestRunId` for the turn the user saw,
  or `expectedNoRuns` for an empty chat. Older clients may omit both.
- An app and a server of version 0.1.0 still understand this one. What their types require is sent
  although nothing here reads it, such as `picks` in a thread's `opens`, or `cwd` and the flags of
  `observability` in the config, which the server adds by itself. A stored event may lose fields, but
  its kind stays: `thread.tags-updated` also tells of groups, `thread.tool-overrides-updated` and
  `thread.issue-synced` are only read.

## Differences from the original

The recordings leave these out:

- Older forms are not read: string writing style, lucide + monogram icon.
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
`registry.rs` (the types it names) and `extra.json` (digests).
