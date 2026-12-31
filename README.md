# Vanish

An app for working with coding agents: Claude Code, Codex and Antigravity, each through its own program and your own account. For Windows and Linux, with the same app on Android to look after your chats from the phone.

- **Chats that go on without you.** Agents run in a small server on your computer. Close the app, and they go on working.
- **Your projects.** Every chat can have a worktree of its own, with files, changes, terminals and a browser beside it.
- **Your computers.** Reach your other PCs over Tailscale and rented machines over SSH. There is no account to make and nothing in a cloud.
- **Work on a schedule.** Tasks at set times, and workflows of several steps in one file.

[Install it](docs/user/installing.md) · [How to use it](docs/user/README.md) · [Privacy policy](docs/user/privacy.md)

## Build it

You need Rust, [Native Shell](https://nsh.dev) 0.11.1 (`nsh`), Node.js for the scripts, and Git.

```sh
(cd rust/crates/vanish-claude/worker && npm ci)                    # what Claude Code needs
(cd rust && cargo build --release -p vanish-server -p vanish-ssh)  # the server
cd app && nsh run --target windows                                 # the app, or --target linux
```

[app/README.md](app/README.md) says how the app is tested and packaged, and [AGENTS.md](AGENTS.md) how the code is laid out and what to watch out for.

## Origin and license

Vanish began as a port of [T3 Code](https://github.com/pingdotgg/t3code) to Rust and Native Shell. It is not made, supported or endorsed by T3 Tools Inc. The code that derives from T3 Code is under its MIT license, which is in [LICENSE](LICENSE). The notices of everything else that ships with Vanish are in the app under Settings, Licenses.
