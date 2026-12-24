# vanish-textgen

Chat titles, commit messages and branch names, each from one run of the vendor's own program with
the user's account: `claude -p`, `codex exec` or `agy acp`. Prompts, input limits, timeouts and
second attempts are those of the TypeScript server; only the product's name differs.

## Using it

`TextGenerator::new(accounts, git, github, title_folder)`, where `accounts` implements `Accounts`:
the settings, the account snapshots, and the program of a chosen model, held against updates and
sign-ins while it runs. Then `thread_title`, `commit_message` and `branch_name`. An `Error` carries
the text for the user; the caller falls back to its plain title or branch name. Dropping the future
ends the program with everything it started.

Each call is one request. First titles are tried again by the caller (`Host::generate_title`), not
here.

## What a run may do

- **Claude**: no tools, hooks, slash commands, MCP servers or saved session. Titles run in the one
  `title_folder`, because Claude Code keeps an entry per folder. A second start happens only when
  an old version refuses `--no-session-persistence`, or when a request with images failed: it is
  sent again without them.
- **Codex**: read-only and ephemeral, without plugins, apps, hooks or MCP servers. These have to be
  listed first (`codex mcp list`), since no setting turns all of them off; a failure there ends the
  request.
- **Antigravity**: a new empty folder, no files served, no MCP servers. A tool, a permission or a
  question ends the request, and so do hooks or MCP servers in the user's profile, which would run
  unasked. The session's own files are deleted from the profile afterwards.

## Which account

The user's choice for short texts, or for commit messages and branch names their own. At a used-up
limit another model of the *same* account is tried. When the account is off, missing or signed out,
the chat's own account stands in, or without a chat the one of the default model. No other account
is ever used.

## Compared with the original

- Direct requests to model APIs (the `textGenerators` setting) are gone, and so are pull request
  texts and review guides.
- The original moved to any other account that worked, also at a limit.
- Antigravity: whether a saved session is ours is decided by when its files were created, instead of
  reading `agy`'s database; an old model name selects its current family.

## Tests

```sh
cargo test -p vanish-textgen      # needs `node`
```

No test starts a real vendor program. `tests/record` makes the fixtures from the TypeScript server:
`texts.mjs` prompts, schemas and text rules, `runs.mjs` arguments, stdin and results of its Claude
and Codex generators against `tests/fake/vendor.mjs`, which the Rust tests start as well.
