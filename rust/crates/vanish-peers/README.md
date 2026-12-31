# vanish-peers

What two Vanish servers of the same person do for each other. There is no pairing and nothing stays
open between them: a server asks when somebody wants something of it.

## Who is another computer

`Directory` looks when it is asked, never by itself. It knows two kinds of computers:

- the devices of the same Tailscale user, as Tailscale lists them. The other server checks every
  question with `whois`, as it does for the apps;
- servers over SSH that a connected app of this computer *offers* (`peers.offer`) for as long as it
  runs. A server never opens SSH itself. Nothing offers a way back, so an SSH server cannot reach
  this computer.

`peer_computers` remembers the names of those that answered, to say which one does not answer now.
Concurrent lookups for offline computers share one completed scan. A new lookup can retry
immediately, and an offer or withdrawal invalidates routes from an earlier scan.

## A chat moves

```text
here                                        there
departing: ask       POST moves/check-target  verified account, model, project and policy
           pack           PUT  moves/<id>   received: conversation, files, bundle of the branch
confirmingImport          POST moves/<id>/land   landing: branch, worktree, chat in one transaction
departed                                    landed
```

- A user can schedule a move for the current turn. Keep the chosen destination, run id and latest
  instruction row together. Check the boundary again in the command that makes the thread read-only.
  A queue, open request, working subagent or mutable background task prevents departure. The outgoing
  session must also confirm it is idle before packing.
- **Stop, then move** records the user's confirmed stop with the pending move. Only an interrupted
  terminal reported by the provider for that move counts. A missing worker, a restart or an
  unanswered interrupt leaves the thread here.
- Resume pending moves and connection waits from storage. To go back after arrival, start a new
  move from the current owner. SSH alone supplies no reverse route.
- The picker estimates changed file bytes and shows up to 32 untracked paths within 8 KiB.
  The choice covers the entire list, including subagent worktrees. A new or missing path or
  a later instruction requires another review, even for an immediate move. A pending rewind
  holds the move here. Once departure starts, the source cannot rewind.
- Only one pack writes to the outgoing volume at a time. Reserve the source checkouts together
  against Git operations, turn starts and restores. Other active chats keep the move here.
  Use dedicated worktrees for parallel work. No project uploads use private copies of the
  allowed files. Check the source after packing and again after upload, before recording
  `confirmingImport`. A changed checkout stays here for review. A Vanish save in progress
  stops the final check. From that check through confirmation, overlapping editor saves
  must be retried. Other programs can still edit the files.
- Both the sidebar and the agent's request show the destination project, folder, account, instance
  and model. A matching public sign-in can be suggested only when unique. An instance id means
  something only on its own machine. Without a unique match, choose an account explicitly.
  If a project has to be added, check the destination again after it finishes cloning.
- Both machines check the repository's current Git remote. Even a supplied project id has to match.
  A chat without a project keeps its own folder. The chosen account must be signed in, enabled for
  the project and offer the requested model. No other account or model takes its place.
- Keep the confirmation in pending and departing moves and with the imported first instruction
  and its run. Check it before packing and before and after checkout. Under the workspace lease,
  check the public account identity, project and actual checkout again before sending the
  instruction, including on restart or retry. A refused instruction must be resolved before
  moving the chat again.
- Update the app and both servers before moving. An older peer cannot confirm the exact choice.
  A move without that confirmation must be started again unless it already reached the confirmation
  stage. In that case the sender still waits for the destination's receipt. If an older chat landed
  and its first instruction is still pending, check the account and project before retrying it.
- `confirmingImport` is written before landing is asked for. From then on only the other computer
  knows whether the chat is there, so a lost answer is asked again and never answered by a guess.
- The id of the move is the id of everything it makes there, so asking twice makes one chat.
- A landing owns a newly created checkout only while its Git metadata still names that move.
  Recovery also checks other committed chats and receipts. An older checkout without proof
  stays in place for review. A No project folder must still have its original file identity
  and the temporary marker of this particular move. Importing the chat retires the marker.
- If a worker disappears before it records the outcome, the next landing or withdrawal checks
  for the imported chat before taking anything back. A pending answer keeps the source read-only.
  A quick reply without progress uses the same retry delay as an interrupted connection.
- On restart, finish interrupted landings and clear abandoned files before writing new parcels
  or changing a receipt. Discovery and read-only status checks stay available during cleanup.
  An overlapping retry can replace only the upload it saw when it began. Once landing starts,
  even a late upload gets the ownership receipt.
- Landing confirms ownership. The destination commits the first instruction with the chat in
  `importedTurn`. A restart checks the command receipt and reuses the same ids without needing
  the upload again. A refusal leaves a visible reason and requires a user retry. Stop or another
  accepted message clears the pending instruction. Provider startup is reported by the run.
- A cancel before confirmation gives the chat back here. Afterwards the sender records
  `cancelRequested` before asking `POST moves/<id>/status` and, if needed, `POST moves/<id>/withdraw`.
  It asks again after a restart or reconnect. While the answer is uncertain, this copy stays read-only.
  If the other computer already has the chat, it keeps it. Otherwise a withdrawal prevents late uploads.
- A received upload expires after one day. Keep its failure receipt and the final receipts of all
  moves. The other computer can be away for longer. For receipts forgotten by an older version,
  the destination also checks the id the chat would have there.
- Here nothing is deleted, not even afterwards. No login and no folder of an account goes along: the
  chat goes on with the confirmed account there and starts a new session of its agent with
  the conversation as context.
- The source keeps the full archive. Only conversation since the last effective `/clear` goes
  along, including its files and subagent reports. A scheduled task's fresh session does not
  clear the chat. A queued prompt cancelled before it ran and a rolled-back turn stay behind.
  Turns the agent started still go along if they were interrupted. These rules apply before
  the message and file limits and on each subsequent move.

### What a retry costs

The sender reads the project, the newest 500 child tasks and the bounded conversation in one
database snapshot. It releases that reader before looking for message files. Newest messages have
first claim on the 200 MiB attachment allowance. One private copy per id goes into the outgoing
folder after checking that at least 8 MiB will remain free. The history names missing and oversized
files. The receiver checks the ids and sizes against the messages. A later change or deletion on
the source stops the move before landing.

An interrupted PUT leaves no reusable parts. A retry packs again and sends the whole body.
For example, losing a 200 MiB upload after 1%, 50% or 95% repeats 2, 100 or 190 MiB respectively.
Losing the reply to a landing request only repeats the status or landing request.

Each upload writes a new private folder. The receipt selects it in one commit, so even a crash
during replacement leaves the previous upload or the new one intact. Background tasks remove
retired folders after the writer and the source checkout are free. Startup retries busy files.

The receiver reserves space per destination volume. Overlapping copies share the unpromised
space and leave at least 8 MiB for receipts and the database. Before writing permanent attachment
bytes it records each newly created file's identity beside the upload manifest. Recovery checks
the manifest, the original bytes and stored references before removing any uncommitted copy.
An identical file already in place can be reused without reserving or copying its bytes again.

Local debug logs group database, packing and upload times by move id. Packing includes the database
read. The upload records total body bytes, bytes queued, time to the first queued chunk and whether
the peer confirmed receipt. Queuing can precede a connection. The destination records body bytes
read, time to the first nonempty frame, import time and time spent handling the first instruction.
The last measure includes retries and can end with an instruction still pending.

The test `interrupted_files_leave_at_most_four_chunks_in_flight` prints receiver counts and elapsed
times for a synthetic file with `--nocapture`. It exercises the four-slot, 64 KiB file channel
without a network or an account.

## Work for an agent there

An agent's tool with `environmentId` goes to `POST /api/peer/tools` and runs there with at most the
modes of the chat that asks. A task (`delegate_task`) makes a chat there and a record here. `Work`
starts from that record alone, so it finds its tasks again after a restart. It asks with a request
that the other side holds open until something happened, and hands on questions and the result. While
the other computer is away it asks after growing pauses.

The first result of a task stands. A stop that did not get through is owed (`stoppedThere`) and is
repeated until the other computer has heard it.
