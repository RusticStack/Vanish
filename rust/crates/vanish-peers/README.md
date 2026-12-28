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

## A chat moves

```text
here                                        there
departing: ask            POST moves/check  a project with the repository, the program signed in?
           pack           PUT  moves/<id>   received: conversation, files, bundle of the branch
confirmingImport          POST moves/<id>/land   landing: branch, worktree, chat in one transaction
departed                                    landed
```

- `confirmingImport` is written before landing is asked for. From then on only the other computer
  knows whether the chat is there, so a lost answer is asked again and never answered by a guess.
- The id of the move is the id of everything it makes there, so asking twice makes one chat.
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
  chat goes on with the account that is signed in there, and starts a new session of its agent with
  the conversation as context.

## Work for an agent there

An agent's tool with `environmentId` goes to `POST /api/peer/tools` and runs there with at most the
modes of the chat that asks. A task (`delegate_task`) makes a chat there and a record here. `Work`
starts from that record alone, so it finds its tasks again after a restart. It asks with a request
that the other side holds open until something happened, and hands on questions and the result. While
the other computer is away it asks after growing pauses.

The first result of a task stands. A stop that did not get through is owed (`stoppedThere`) and is
repeated until the other computer has heard it.
