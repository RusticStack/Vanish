# vanish-native

The binding between Vanish's Rust and its TSX. It hands TSX small plain values and what changed, and holds no logic of its own. TypeScript declarations are generated into `app/.nsh/types/vanish-native.d.ts`.

## What it covers

`Diagnostics`, the local log, and the pattern for what is added later:

| Call | What it shows |
| --- | --- |
| `start(version)` | A plain value back (`StartReport`): did the last run end normally, and where the log is |
| `ended(reason)` | A call that only records |
| `recent()` | A list that changes, as a `Signal` a `List` reads |
| `note(line)` | The one way TSX changes that list |
| `openLog()` | Work TSX may not do itself (its sandbox refuses the file) |

The panic hook is installed when the module loads and writes the message (quoted data removed, 300 characters), the place and a backtrace (16 KiB). The log rotates at 256 KiB. A lock on `session.lock` tells a second instance from a run that did not end. Nothing is sent anywhere, and no chat text belongs in it. The headless runner of `nsh test` writes no log unless `VANISH_LOG_DIR` is set.

## What is missing

The vanish-client binding (projects, threads, settings, commands) and the vanish-timeline binding (chat rows). A crash outside Rust (the operating system ends the process) leaves no entry: only the next start says the run broke off.

## TypeScript it replaces

Nothing one to one. `apps/desktop`'s main-process logging is the nearest.
