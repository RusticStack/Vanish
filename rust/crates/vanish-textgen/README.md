# vanish-textgen

Chat titles, commit messages and branch names, each from one run of the vendor's own program with
the user's account: `claude -p` or `codex exec`.

## Using it

`TextGenerator::new(accounts, git, sources, title_folder)`, where `accounts` implements `Accounts`:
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

## Which account

The user's choice for short texts, or for commit messages and branch names their own. At a used-up
limit another model of the *same* account is tried. When the account is off, missing or signed out,
the chat's own account stands in, or without a chat the one of the default model. No other account
is ever used.

Antigravity never writes a text: Google's terms allow its program in a chat, but not as a model
behind other software. An account of it counts as off here.

## Decisions

- There are no direct requests to model APIs.
- Titles can use the subject of a message link through `vanish_github::Providers`. Only
  `github.com` and an exact Gitea instance already signed in to `gt` may answer.

## Tests

```sh
cargo test -p vanish-textgen      # needs `node`
```

No test starts a real vendor program. `tests/fixtures` holds recordings: `texts.json.gz` prompts,
schemas and text rules, `runs.json.gz` arguments, stdin and results for Claude and Codex, played by
`tests/fake/vendor.mjs`.
