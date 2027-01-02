# The Vanish app

For Windows, Linux and Android, built with NSH 0.11.1 (`nsh` below; NSH changes a lot before 1.0, so use this version).

`src/ui` holds the controls (`src/ui/README.md`), `src/shell` the window, navigation and shortcuts, `src/features/<name>` the screens, `src/fixtures` invented data, `ext/vanish-native` the Rust binding. The design is in `DESIGN.md`.

## Finding a chat

The project name returns to its last chat. The arrow folds the project. A branch works the same way for one checkout. The current chat keeps a place in the preview, along with pins and requests. **All chats** and the worktree count open longer lists. **Projects** includes empty projects and offers a new chat, pinning and settings. **History** includes older chats in the current scope.

The counts at the top find chats waiting for you, running, failed or unread, even inside folded projects. A failed reply can also be unread. Close the filter to return to the same folds. Search with **Ctrl+L** on desktop or the field on the phone. **Escape** or Back leaves the search before the view underneath it.

## Finished replies

Opening a saved chat does not start its agent. **Finished** refers to the reply. Tap the line by the message field to see whether its provider session is idle, still needed, released or unconfirmed on the computer running it. Shared programs and separate terminals can still use memory.

For an idle session, **Release session** keeps the conversation and the unsent draft. The next message can take longer to start. The action is also in the chat menu and command palette, with **Ctrl+Shift+R** on desktop. It is unavailable while offline or when the server cannot confirm that the conversation can resume. The server checks again before closing.

## Moving a thread to another computer

On desktop or phone, open the thread menu while the agent is working. Choose **Move after this turn** to let it finish, or **Stop, then move** to ask it to stop. Choose a machine, project and account. Stopping needs a separate confirmation. Both commands are in the command palette and can be assigned shortcuts in Settings. On an older server, wait for the turn to finish and use **Continue on another machine**.

The thread shows the destination. Use **Cancel move** there to keep working on this computer. Cancelling a move won’t restart a stopped turn. A new message, queued instruction, unanswered question or unfinished background task can prevent departure. Check the message in the thread before trying again.

The device keeps a copy of each submitted continuation note. If a move stops, reopen the picker and choose **Use saved note** to restore one. The editor saves any newer text before switching. **Discard saved note** removes just the selected copy.

The destination checks the account and checkout again before giving the first instruction to the agent. If it cannot start, review the account and folder, then retry or send a replacement instruction before moving the thread again.

After arrival the original stays readable. To move back, start another move from the new owner. It needs a route to the original computer. An SSH connection in the other direction alone won’t provide one.

## Unsent messages

Starting another chat keeps the current draft in the sidebar with its attachments, tabs and terminals. A draft with only open tabs or a terminal appears as **Tabs and terminals**. Restoring a prompt from the stash keeps the original there until the draft and its attachments have been saved. If saving fails, take it back again in the same draft.

On a phone, sending while offline keeps the selected model, modes and fresh-session choice. Vanish checks the draft and its attachments again before sending when the computer reconnects. A changed draft, a missing file or an older queued message without those choices needs review. Decline a request after reconnecting. A reason typed offline stays in the field.

After a lost reply, retrying the same message uses its original ID. **Discard draft** starts over, and **Undo** brings the attempt back.

## When an address starts reaching a different computer

Vanish checks the server id before resuming chats, notifications or offline commands. A
different address or label for the same server keeps the connection's history. If the server
id changes, restore the original address or SSH alias to deliver any waiting changes.

To use the new server, remove the old connection and add it again. On a phone, use the
computer's menu. For a failed WSL or Tailscale connection, choose **Forget connection**
in **Settings → Environments**, then switch it on again. Leave the program installed when
you only want to change the connection. The new connection gets a fresh key. Offline changes
stay with the old one. Reconnect to the original server before removing the connection
if you need to deliver those changes.

If you intentionally replaced the server data on this computer, choose **Use replacement**
under **Settings → Environments → This computer**. Check the id, confirm, then quit
and reopen Vanish. Each local server has its own chats, drafts and pending changes.
If you later restore the original server data, choose it the same way to resume its work.

## Before building

Run builds inside the checkout so rustup uses the nightly pinned in `rust-toolchain.toml` for both NSH and `ext/vanish-native`. The repository's `.cargo/config.toml` sets the number of compiler frontend threads and links the Windows C runtime statically.

Set a target folder outside the repository; the build of the binding is large and its first run takes a long time:

```sh
export CARGO_TARGET_DIR=<folder> CARGO_BUILD_JOBS=6
```

`nsh` writes into `app/.nsh`, so two runs in one checkout disturb each other.

## Run

```sh
nsh run --target windows    # or: nsh dev, to reload as files change
```

## Test

```sh
nsh check                                   # types
node scripts/screens-test.mjs               # every screen with invented data and without cargo, or only the files you name
node scripts/screens-test.mjs --native      # Windows, real binding and invented chats, with the window hidden
VANISH_FIXTURES=1 nsh test App.test.tsx     # one file with the real vanish-native, and scripts/*-live.mjs with a real server
cd ext/vanish-native && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

GitHub runs the tests of a push to `main` and of a pull request, on Windows and Linux (`.github/workflows/test.yml`): only what changed and what uses it, counted from the last push that was green. `gh workflow run Test` tests everything, `gh run watch` follows it and `gh run view --log-failed` shows what went wrong. The tests that need a real server (`scripts/*-live.mjs` and the like) do not run there.

Changes to the binding, its Rust dependencies, its callers or the tests of that boundary also run `--native`. It checks the generated declarations against the stand-in in `scripts/mirror/bindings.ts`, starts with a fresh home and tests recovery after an interrupted run, a long chat, attachment chips and a search reply that arrives after changing chats. It also exercises the long composer, folded diffs, background rules, move review and the Git remotes and large files panels on desktop and phone. GitHub runs `--native --check` and `--native --host-only` in separate checkouts so the Windows host can build alongside the type check. The host test prints timings and saves pictures in `.nsh/test`. GitHub keeps those pictures for one day in `native-screens`.

## Windows measurements

Changes to **Startup**, its scripts and the source locations it instruments run the quick `harness` job in **Test**. It checks which jobs run, both versions of the probes, the seed, split log entries and sample counts. From the repository root, with commit `2cc72c6c` available locally, run `node --test .github/affected.test.mjs app/scripts/measure/copy.test.mjs` and `pwsh -NoProfile -File app/scripts/measure/test.ps1`.

Run **Startup** by hand to package a Windows copy with the shipping runner profile. Check **Time the original desktop** for a comparison with `2cc72c6c`. Both versions use the same probes and invented server on one hosted machine, with separate profiles. In the `startup` artifact, `summary.json` combines the launches by case, with package time and peak working sets. The build files record the effective runner flags and `identities.json` records commits and executable hashes. Results for the original have the prefix `before-`. Its build runs second and can reuse compiled dependencies.

Each version gets 30 launches with each of four starting conditions. An empty cache starts cold. A warm cache, a disconnected server and an interrupted previous run all start with a saved list and open chat. The app must read a recorded message through the chat timeline. On reconnect the harness checks the saved resume cursor and the fixture sends no replacement chat. The first picture, visible thread title, one-letter edit in the composer and fresh title when connected are frame estimates. In a comparison, launches alternate in six groups of five per case. Check all 30 observations together.

Idle with 10 or 2,000 chats and streaming with 2,000 chats each get four independent 30-second windows after 10 seconds to settle. In a pair each build goes first twice. CPU percentages use the measured duration for each process. The fixture writes to three chats during streaming. `activeStreams` counts chats with deltas sent to a subscriber during the sample, normally just the open chat.

Six typing runs insert 512 characters each into an empty or a 20,001-character draft, with no writers or three requesting 30 or 200 pieces per second each. The app records the editor callback and the first two frame callbacks, checks the text after each change and counts how often the end was in view. These times omit hardware input and display latency. See `scripts/measure/run.ps1` to repeat the measurements on a dedicated machine.

## Package

```sh
node scripts/version.mjs 1.2.0         # the one version of app, server and packages
node scripts/package.mjs windows      # installers and zips, or linux (on Linux), or android
node scripts/package.mjs android --play  # Android App Bundle with updates managed by Google Play
node scripts/release.mjs              # all of them, with notes and checksums; publishes nothing
```

Each script says at its top what it needs. Try packages with `--trial` to give the app an id of its own and leave an installed Vanish alone. On Linux, `./install.sh` in an unpacked desktop folder puts the app into the start menu.

| Files in the release | What comes with them |
| --- | --- |
| `Vanish-…` | The usual offline installer or archive with the local server and both Linux servers. Existing apps and older setup scripts keep using these names. Android keeps its APK. |
| `VanishDesktop-…` | The smaller Windows or Linux desktop with its own local server and Claude worker. The first deployment to a different Linux processor, or from Windows to Linux, needs internet on the desktop. |
| `VanishServer-…-linux-x86_64.tar.gz`, `VanishServer-…-linux-aarch64.tar.gz` | One Linux server, its Claude worker archive, notices and removal script. These also supply compact desktops with the files for SSH and WSL. |

Both desktop packages compare the server and worker checksums with the remote before reading the large files. The offline package uses `server/checksums` and verifies the local files before uploading them. The compact package uses `server/deployment`.

On a compact desktop, the local Vanish program gets the exact version and processor from the public release when needed. It verifies the signature, app id, version, URL, size and digest before unpacking. The desktop checks each file against the hashes in its own `server/deployment` before sending it. A cached copy works offline for that version. The remote computer needs no access to GitHub. For a first installation with no internet, take the offline bundle.

The **Desktop packages** workflow builds the unsigned desktop and server packages without the release keys. It can repeat the app build on the same runner with a warm target directory. The logs show active compiler wall time, summed compiler and link time, NSH packaging time outside active Rust compilation, and each archive's compression time, download and installed bytes. Parallel compiler processes overlap, so their summed seconds can exceed wall time. The release runs the unsigned builds and tests after the same checks. Both must pass before signing.

The release workflow also validates and signs an Android App Bundle for the Google Play closed test. Download the `google-play` artifact within a day and check its `SHA256SUMS`. Upload only the signed `.aab` from a real run to the closed track. The GitHub release carries the standalone APK. Both variants use the same application ID, so a phone may need to remove one before installing the other if Play uses a different signing key.

A release is made on GitHub: `gh workflow run Release` tests everything, makes the packages of all systems, signs them and leaves a draft of the release that only the owner sees (`.github/workflows/release.yml`). Read its notes, try its packages, then publish it on the page of the releases. `gh workflow run Release -f trial=true` tries all that with made-up keys: no draft, and the packages stay with the run for a day. The real keys are secrets of the environment `release` (Settings > Environments), which only `main` may use:

```sh
gh secret set VANISH_UPDATE_KEY --env release < vanish-update.secret      # what nsh keygen wrote
base64 -w 0 <keystore> | gh secret set ANDROID_KEYSTORE --env release     # with the key "vanish"
gh secret set NSH_KEYSTORE_PASSWORD --env release                         # asks for it
```

`setup/windows.ps1` and `setup/linux.sh` prepare a whole computer from the newest release. They find it by the names in its `SHA256SUMS`. Choose `-Compact` on Windows or `--compact` on a Linux desktop to use the smaller package. Choose `-Offline` or `--offline` to switch back. Updates keep the choice. Linux without a desktop and Linux ARM64 take only their own server. Use `~/.local/opt/Vanish/install.sh --remove` to remove it and keep the chats. `node --test setup/test.mjs` tries both setups with invented programs.

The app updates itself from the public releases of this repository, which the server of a connected computer downloads for it (`src/shell/updates.ts`, `vanish-server/src/updates.rs`). Keep the original file names and `latest.json` for offline desktops, Android and older installations. In particular, older ARM64 servers update themselves from the complete Linux x64 package. Compact desktops use `desktop.json`. Headless Linux services use `servers.json` with the separate id `dev.rusticstack.vanish.server`. All three manifests have a matching `.sig` made by NSH and checked against `updater.publicKey` in `nsh.json`. Losing the private key means installing the next version by hand everywhere.

A server running as a service replaces itself when somebody presses **Update** on another computer (`vanish-server/src/self_update.rs`). It expects itself in the folder where `package.mjs` and setup put it. The new version must pass `vanish try-out` with a copy of the database before it takes over.

Packaged builds run as a single instance and claim `vanish://` links: the first start of a packaged exe writes that claim to the user's registry, pointing at that exe.

## Icons

`node scripts/icon.mjs <lucide name>` adds a glyph; with no name it also remakes `assets/icon.svg` from the logo in `src/shell/brand/mark.ts`.

## Logs

Starts, normal ends and Rust panics go to `%LOCALAPPDATA%/dev.rusticstack.vanish/logs/vanish.log` (Linux: `~/.local/state/dev.rusticstack.vanish`), two files of at most 256 KiB, on this computer only. `VANISH_LOG_DIR` moves them.
