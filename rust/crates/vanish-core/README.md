# vanish-core

The orchestration core: commands come in, events and effects come out, one SQLite file holds the
state. The table at the top of `src/lib.rs` says which module does what.

A command takes this way: `dispatch` checks its receipt, takes the thread's lock and collects the
`Facts`; `decide` reads records and answers with events and effects, and touches nothing else;
`store` writes receipt, events, rows and outbox in one transaction and publishes them after it.
`effects` then does what the outbox says, `sessions` turns what providers report into events, and
`react` sends the commands that follow from events.

- `model` holds the shared types: commands, events, effects, `Facts`, errors with the tag and
  message clients know, the provider traits. Contract types are used as they are.
- `testing` (feature `testing`) reads the recordings in `tests/fixtures` into the crate's types and
  compares a result with its recording (`compare`, `diff`). `folder()` gives a test its folder and
  deletes it when the test's thread ends.
- A commit calls `read::apply_derived` and `streams::attention::record`, so what lists and the
  notifications need is written with the events and never computed later.
- A text that still grows is stored with every piece of it. `store/growing.rs` keeps the cost of
  each time at a few pages: its events are stored without the text and read with what the row holds
  by then. `tests/disk.rs` counts the pages.
- A delivered handoff stays on record. Starting another turn reads earlier prompts only for
  fresh sessions, pending context, a resend or a check for an empty `/compact`. An import reads
  its conversation in order. A bounded handoff selects the rows it can use before reading their
  bodies.

## Sessions (`sessions`)

Open provider sessions and what comes out of them. One `ProviderSession` is one native thread;
a live session is keyed by (session id, thread id), because Codex gives several threads one id.
One task per live session reads its updates; an open, idle session waits on its channels and its
one idle deadline.

**When an idle session closes.** After a successful, resumable reply, Claude Code checks for
release immediately and Antigravity after 30 seconds. Codex, Devin and Grok Build use the normal
two minutes, including when a client still shows the chat. An ACP program without support for
resuming or loading a conversation keeps the longer 30-minute limit. A failed check is retried
with a delay. A zero first delay never means a zero retry interval.

For a completed resumable turn, automatic and manual release both verify the strong native
reference and the same completed turn in the store. The session, provider thread and chat
must still match. A hold, queued turn,
pending approval, goal, active child or undelivered result can prevent release. The pump takes
the open lock before closing and keeps it through the write even if the caller disconnects.
The next send reopens the existing provider thread.

An idle session stays open while a turn, background work or a
detached command runs, while a server the agent left behind listens on a port, and for up to 4
hours while a parent agent still waits for its result. On Windows only the job object of the
agent's program tells whose such a server is: the chats of a Codex account share one app-server, so
there it keeps all of them open. A delegated thread whose result was delivered is archived
at the provider as it closes, so that the vendor's own programs do not list it. On Linux an idle
session whose network is gone (its card was unplugged, or a tunnel came up or went down) is closed
before the next turn, because its connection would hang.

The server builds `Sessions::new(env, live, adapters)` and then calls:

- `use_git`, `use_viewers`, `use_launches` (the same `Arc<Launches>` the effects hold),
  `use_runtime_modes`, `use_machine` (agents' servers and network addresses);
- `viewed(thread)` when a client opens a thread;
- `use_adapters` when accounts change, with `are_working` and `close_instances` around it;
- `continuation_requests` once, and `shutdown`.

A command or effect that writes a thread's records first awaits `barrier(thread)`: provider
snapshots that are still queued come before it.

A rewind with files first checks each target and its populated submodules under the checkout
lease. A missing local Git LFS object stops it before the provider changes. If a later restore
fails after the provider has rewound, the server records the new conversation and lists the
unrestored folders in `rollbackUnrestored`. It keeps the old checkpoint refs for recovery.

Visits, pins and other metadata changes need no live work report. A command that needs one
checks the thread's open sessions, including other threads sharing their session ids. They have
five seconds between them. A session that could not be checked counts as busy.

Codex can start another turn on a finished child. After retries and stops finish, the parent
keeps the child's route and item positions and lets go of its input, including the prompt.

A bridge answers `ProviderSession::work` in one read without waiting for its update channel.
An absent field means the bridge cannot report that kind of work. An absent answer means the
read failed. A failed check or a five-second timeout keeps the session open. The next check is
due after five seconds, then twice as long each time up to two minutes. Two failures in a row
give a warning in the log. `can_move` and `close_if_idle` also wait for a confirmed idle state.
Explicit stops, shutdown and an ended provider stream still release the session.

A usage limit counts only for the sign-in the session was opened with (`SessionLogin`): a session
that outlived a new sign-in says nothing about the account.

Proved by `tests/ingest.rs` (the recorded provider updates) and `tests/sessions.rs` (a scripted
provider: turns, failures, close, detach, shutdown, lost work, the idle rules, an idle session's
cost, and the recorded run endings and session releases).

**Antigravity** (`sessions::acp`): `AcpAdapter::new(env, host, config)` drives the user's own
`agy acp` through `vanish-acp`. The server implements `AcpHost`: the thread's MCP session, the
attachments folder, and `connect` and `session_changed` when its list of accounts wants to know
what a session reported. A chat can be copied only when the running `agy` says so. A command that
runs on after its turn stays a row of that turn; its end, or a reply after a turn, asks for a
continuation run. Why a turn failed is read from the stop reason, the answer to the request and the
last message only (`failure.rs`): a used-up quota with its reset, an account to verify, the network,
a full disk, and a saved conversation that can no longer be sent. After two failures in a row
without a reason the next message starts a fresh session with the chat's context.

**Devin and Grok Build** use `AcpAdapter::cli`. Before sending a prompt the bridge checks the
settings the program confirmed, including a model's current reasoning choices. It waits for the
worker's own completion event even if the parent answers first. Devin reports workers in the
metadata of tool calls. Grok sends session notifications with child and attempt ids. A retry
keeps the existing child chat. A late reply from an earlier attempt cannot finish the retry.
Grok includes cache hits in the prompt total and can mark the count as incomplete.

A Devin terminal belongs to the active chat and turn. The client asks before starting the
command unless both the user and the CLI selected full access. No command starts in plan mode.
The account probe has no terminals. Neither bridge reads a vendor profile.

**Replay (dev)** (`sessions::replay`): `adapter(env, ReplayConfig)` is the same bridge with an
agent in this process. Each of its `SCENES` is a model; every message plays the scene's next turn.

Proof of both: `tests/acp_replay.rs` gives the bridge what the original's adapter was given in
100 recorded tests and compares every update, request and answer. Its lists `LEFT_OUT`, `UNTIL`
and `ANY_ORDER` name what is not compared and why.

## Restarts (`recovery`)

No agent program outlives the server. After a crash, a power cut or a restart the database still
says that turns run; `recovery::at_start` brings that right before anything else starts. It reads
only threads with unfinished work. Threads that share a live session recover in one transaction
so another crash cannot leave a sibling with a stopped session and no continuation. An
unreadable thread is left alone and the others are retried together. A second run changes nothing.

| What the crash left | What brings it right |
|---|---|
| Run preparing or starting, prompt never sent | An agent's or a scheduled prompt, or that of a workflow step, is sent (again). A prompt the user wrote goes back to the queue, which is held until the user looks at it; only a first prompt that a planned restart held up for less than 5 minutes is sent by itself. Three resends that a restart cut are the limit |
| The same, but the app itself wrote it (a child's result, a notification, "continue"), or an agent wrote it and the thread is archived or snoozed, or a stop was asked for, or the provider may have seen the prompt | Cancelled. A child's result and a "continue" are made again |
| Worktree that was being made | The run ends as interrupted and can be tried again |
| Run running, but the provider never took the prompt | As if it had not started: see above |
| Run running | Cancelled, with its attempt, provider turn, nodes and open items. What the agent had written stays. It may go on, see below |
| Run asked to stop | Cancelled, and does not go on |
| Queued prompts of the user | Held. News the lost process would have delivered is dropped from the queue |
| Open approval or question | An approval expires. A question whose card is there stays open: the answer is sent as a message |
| Background command, native subagent | Cancelled; the agent is told in its next turn, or at once when it waited for the work |
| Delegated task | Stays open: the child thread recovers by itself and reports to its parent |
| Provider session, provider thread | Stopped; idle. They are opened again when needed |
| Outbox: sending, steering, stopping, answering | Cancelled: the process it was meant for is gone |
| Outbox: checkpoint, cleanup, title, deletion and the like | Back to pending, and done again |
| Checkpoint that was being taken | Its effect runs again; the run waits for it |
| Thread with a damaged record | Left as it is and logged; the others recover |
| A crash during the recovery itself | The next start goes on with the threads that are left |

**When the app goes on by itself after a restart.** This starts a real turn on the account, so
it happens only if the setting "Continue threads after restarts" is on (it is by default; a
project can differ) and

- the agent was in the middle of a turn, or had ended its turn to wait for a background command
  or a subagent that the restart killed,
- the provider can open exactly that conversation again, and
- nothing came after it in the thread.

It then gets one message: "Continue where you left off…", or a note about the killed work. It does
**not** go on when the user (or the parent agent) had asked it to stop, when it waits for an
approval or an answer, when the thread is archived, deleted, settled or snoozed, when the thread
moved to another provider, when the turn was a maintenance command such as `/compact`, or when it
would be the fourth attempt in a row without a finished turn. One restart sends at most one
message per thread: message, command and run are named after the cut turn, so sending twice has no
effect.

What the server does, in this order. At start: settings, `recovery::at_start`,
`react`'s recovery of delegated tasks, `recovery::active_usage_limits` into
`Launches::observe_persisted`, then the effect worker. At stop: no new commands, stop the effect
worker, `recovery::prepare_for_shutdown`, stop the sessions, `recovery::after_shutdown`; each
step also when the one before failed.

Proof: `tests/recovery.rs` builds 86 states and recovers each in five ways (430 cases); the
original did the same for `tests/fixtures/recovery.jsonl.gz` (`tests/fixtures/README.md`).
Differences from the original: a damaged thread does not stop the recovery, and the last step
(outbox and resends) is one transaction. With 2,000 threads of 21 turns (341 MB), 20 of them at
work, a debug build on a busy PC took 0.9 s to stop, 0.7 s to recover from a crash and 0.05 s to
start after a planned stop (the ignored test in the same file).

## Reactions (`react`)

`Reactors::run` answers committed events. It starts with a pass over the rows, which it repeats
when it falls behind the publications, so nothing below depends on memory. It waits only for known
times (a failed wake's retry, a limit's reset, a cache's end), at most 5 minutes at a time, because
a timer stands still while the computer sleeps. The server calls `use_schedule` before and `run`
after recovery, and `settings_changed` after a settings change.

| Reaction | On | Found again after a restart by |
|---|---|---|
| Queue unread steers again | run ended | pending steer items of an ended run |
| Steer a queued message into the turn | provider turn running | nothing: the run is over, the queue takes the message |
| Start the next queued run | run ended or held, a move or pull request change, a failed capture | queued runs not held, with no active run |
| Release held messages of agents and tasks | run completed | held runs queued before the completed run started |
| Retry a restart continuation | its start failed | failed continuation that is the thread's newest run |
| End a restart load | continuation ended with no retry | nothing: the load ends with its process |
| Give a delegated task its result | child run, subagent or provider thread | `subagents.owes` |
| Settle and offer a completion wake | delivery run ended, a run whose delivery is claimed | `runs.owes` |
| Dismiss a stopped task's questions | task result | pending requests of child threads |
| Release a finished delegate's session | task result | nothing: no session outlives the server |
| Tell the parent of a child's question, and withdraw it | request, task, parent run | pending requests; queued question wakes |
| Tell a sender its steer was dropped | run ended | cancelled steer items of ended runs, receipt by id |
| Agent went on by itself | `Sessions::continuation_requests` | stored at once as a queued run |
| Usage limit: note the reset, continue | run, request, session, error item, settings | limit error items and `limitRecovery` of threads |
| Compact an idle thread before its prompt cache ends, unless its account is at its limit | run completed | nothing: a restart skips it |

A command never offers a wake itself: it holds the lock of the chat that the wake needs. Whatever
claims one also writes the run, and the reaction follows from that.

**The limit reaction starts a turn on the user's account by itself**, so it does so only when the
setting is on when the limit is noted, at the reset the provider named, on the account the turn
failed on, and once: the continuation is named after the failed run, arming and starting check
everything again under the thread's lock, and a look that failed or acted is followed by a pause
that doubles from 5 seconds to 5 minutes. No account is ever changed.

Proof: `tests/reactions` runs the whole core (store, dispatcher, effects, sessions, reactions,
recovery) over a scripted provider, each reaction live and after a restart.

## Pull requests of chats (`pulls`)

`PullRequests::new(env, commands, providers, source)` once per server, then `run()` beside the
reactions after the recovery; dropping the future stops it. It finds the pull request of a chat's
branch, links those an agent creates, keeps their state on the chat, and tells an agent what
happened to one it watches: checks, comments and reviews, conflicts, the end.

One loop serves both sites. GitHub reads up to 25 in a request. Gitea lists pull requests for
branch discovery. Each active Gitea pull request gets its own detail and, while open, checks.
Watches and workflows share the result as soon as it arrives. A closed view drops its read
unless another viewer, watch, snooze or workflow still needs it.

An agent turn gets the primary's CLI and repository when known. Turns in one checkout share
Git reads while its configuration and branch stay the same, for up to 30 seconds. Each turn
checks the current Gitea catalog. A pull request created with `gh pr create` or `gt pr create`
can be linked from the command's output. A merge or close refreshes the link. A bare number
alone cannot distinguish Gitea instances.

| What | Read again after |
|---|---|
| Watched, checks pending | 30 s |
| Watched | 2 min |
| Open, somebody has the app in front of them | 1 min, 5 min when nothing changed for 30 min, 15 min after a day |
| Open, nobody has looked for 10 min | 15 min |
| Merged without a time, closed less than a day ago, or not readable | a look at the app, at most every 15 min |
| Anything else, or a settled chat | never |

With nothing open and nothing watched there is no timer and no request. A failed read waits 60 s,
doubling to 15 min. A rate limit pauses its host. Two failed Gitea reads release the awake
hold until checks can be confirmed again. A missing CLI or signed-out account releases it
immediately and ends the watch after eight attempts.

A branch is looked up when a chat gets one, when its run ends, when somebody opens it and
on a look for a pull request opened elsewhere. View-only requests are dropped if the chat
has closed before the lookup starts.

- `somebody_looks()`: call it whenever a client reports that it is in front. It is cheap.
- `refresh(pulls)`: read these soon. `read(pull)`: the state now, for a caller who waits.
- `follow(pull)`: every reading of one, for `Host::follow_pull_request` of vanish-workflows.
- `checks_running()`: whether checks of a watched one run, for keeping the PC awake.

## Chats that settle by themselves (`settling`)

`Settling::open(env, commands, pulls, host)`, then `run()` like the above. A chat settles after its
quiet days, after its pull request was merged or closed, when its run only looked and said nothing,
and a delegate when its work is done. Each open chat has the next time at which it can become due;
the loop sleeps until the earliest and looks at a chat again when something happens to it. A snooze
that ends is such a time too.

- `settings_changed()`: after every change of the settings.
- `script_waits(thread)`: whether cleanup must leave the chat's worktree alone.
- `Host`: whether a program runs in a chat's terminals, closing them, and running the project's
  settle script. A row of `settle_scripts` is written with the settlement and goes when the script's
  command has reached its shell, so a restart in between loses none. The last open chat of a worktree
  decides when it runs, and it runs once for all of them.

Differences from the original, both parts: no sweep every minute; an open pull request nobody
looks at is read every 15 min; a closed one is read again only on a look; stacks come from branches
only; the state of a branch's pull request is stored with it (`branchPullRequest.snapshot`), so
settling needs no request; no lines added and deleted, no author picture.

Proof: `tests/pulls.rs` and `tests/settling.rs` with fake `gh` and `gt` and a clock the tests move, and the
rules in `settling/rules.rs`. 30 open GitHub pull requests of 4 repositories in 50 chats take 2 requests.

## Starts of delegated turns (`effects::launches`)

Agents start children in batches. `Launches` lets them go one account at a time so that they do
not run it into its limit: a limit holds them until its reset, a refused request (429, overloaded)
slows them down, parents take turns. Nothing starts on an account whose first check has not
ended. A turn the user starts never waits.

The server implements `Accounts` over its provider list and marks it changed after every change of
sign-in, models or usage limits. Instances that use the same sign-in folder must name the same
`sign_in`. `tests/fixtures/launches.jsonl.gz` holds 400 random sequences the original
went through.

## Reads and subscriptions (`read`, `streams`)

`read` turns rows into what clients see and never writes, apart from the two functions the store
calls in a commit: `apply_derived` keeps one finished shell row per thread and the message search
index, so the thread list is read, not computed.

`streams::CoreStreams` is a `vanish_rpc::Service`: forward the tags in `CoreStreams::METHODS` to it
and use its `pacing`. It answers the subscriptions (shell, thread, command output, prompt
suggestion, attention) and the reads that answer once (projection, one item, search, archived,
family, titles). `Live` is the same `Arc` the provider sessions write into. The HTTP history page
is `read::history_page`, errors have the tags clients know. For ordinary local pages it
seeks backwards from the oldest item by ordinal and id and keeps one extra row. A fork,
a missing anchor or a stop that needs an earlier request can require the full timeline.

Nothing runs for a thread nobody looks at: no task, no timer, no memory. A subscription reads the
table it needs and then follows the publications of the store; one that falls more than 1,000
events or 8 MiB behind fails and the client subscribes again with its sequence. Shell and thread
subscriptions release the opening JSON after sending it. A thread resume takes at most 128 events
and 1 MiB, measured on stored and expanded events. It coalesces updates before reading growing
texts in the same database snapshot. A larger replay gets a snapshot instead.

A shell reads repository identities from memory. Opening the list, a project change or a remote
edit starts discovery. The server publishes the results together. A missing `repositoryIdentity`
means the lookup is pending. A confirmed absence clears the old identity with `null`.

**Attention**, for notifications of an app in the background: the commit that changes a run or a
request also writes the row, so nothing is lost between commit and send. A subscription with no
cursor gets the requests still open; with one, every later row. `cleared` is only sent for items the
subscriber has. The table keeps 1,000 rows and 30 days; an older cursor gets a `gap`.

Differences from the original:

- Not here: deferred work and turn folding, the detached prompt of a history gap, history anchors,
  `omitOlderSettled` and `omitIdleSubagents`.
- A shell snapshot's sequence may be higher than the original's for the same rows.
- Find matches what a chat shows, except labels of file links, skill names and themed images
  beyond bare paths.
- Pruning events must write `meta.events_pruned_through`, or a resume over pruned events replays
  too little.

Proof: `tests/reads.rs` and `tests/streams.rs` against `projections.jsonl.gz` and
`streams.jsonl.gz`; attention has no recording, its rules are `tests/attention.rs`;
`tests/query_plans.rs` shows that no client read walks a table that grows with the chats.
`tests/measure_reads.rs` (ignored, release) measures open times.

## Recordings

- `tests/loader.rs` reads every case of every fixture and writes it back. It lists the only
  differences: decoding defaults of `vanish-contracts` and a few values the recorded tests planted.
  Rows that are `{}` or `{"obsolete":true}` are test placeholders and are left out.
- `tests/completeness.rs` lists, per command type, what a state does not hold. A state is a full
  dump of the test's database except receipts and the event log, so a replayed command id has no
  receipt, and many threads have no project row because their test never made one.
- Settings rows hold spans as `{"value":{"_tag":"Millis"}}`; the loader turns them into numbers.
  The `managedPolicy` of a case is ignored: there is no managed policy any more.

Build and test: `cargo test -p vanish-core` (the tests turn the `testing` feature on).
