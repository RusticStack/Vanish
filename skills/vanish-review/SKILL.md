---
name: vanish-review
description: Give a change to one or two models of other vendors that try to break it, run again what they claim, and report only what a command has proved. Use only when the user asks for a review by other models. Never start it by yourself, each helper uses the user's plan.
---

# A review by other models

Whoever wrote a change believes in it. Here others try to break it, and you believe them only what
you have seen fail yourself.

**The user starts this, nobody else.** After a change you may offer it in one sentence. A helper or a
subagent never starts one. Without the tool `delegate_task` it does not work: say so and stop.

## 1. Take the change

- It is what the user names. Otherwise it is the uncommitted work with its new files, and if there
  is none, the commits of this branch since it left the default branch. If that is empty, say so.
- For the default branch, check `git config --local --get vanish.primaryRemote`. A branch can track
  the mirror. If the user named a pull request, read it with `gh` for GitHub or `gt` for Gitea.
  Match the exact signed-in instance, including port and base path, before requesting anything.
- Keep the output of `git rev-parse HEAD` and `git status --porcelain` for step 5.
- Leave out lock files, generated files and pictures, and name them in the report. The diff goes to
  the helpers' vendors: leave out every file with keys or passwords too.
- Above about 2,000 changed lines ask the user which part matters most.

## 2. Choose the helpers

Ask `orchestrator_capabilities` which providers work now. Take one model each of one or two vendors
other than your own, a strong one, not the fastest. If yours is the only vendor, take another model
of it, or the same one if there is no other. The user's own choice comes first.

Say in one sentence who reviews and that **each helper uses the user's plan with its vendor**. If this
chat asks before it runs commands, say too that the helpers' questions will come to the user. Then
go on without waiting for an answer.

## 3. Give them the diff

One `delegate_task` each, all at once, with `role: "review"` and the `target`. Leave out
`runtimeMode`: a helper has the permissions of this chat. Never ask for more, and take a refusal as
the end of that helper. The helpers do not hear of each other. The `task` holds, in this order:

1. What the change is for, in two or three sentences, without your doubts and without praise.
2. The folder, the commit it is based on, and the whole diff with the text of new files.
3. These rules, word for word:

   > Try to break this change. Look for wrong results, lost data, races, unhandled errors, security
   > holes, and callers that the change forgot. Style, names and wishes do not count.
   > Read only: change no file of the project, no branch and no setting, install nothing, send
   > nothing anywhere. What you need to try something out goes into a new folder in the system's
   > temporary folder. Start no helpers.
   > Give at most eight findings, the worst first. For each: file and line, what goes wrong and
   > when, the exact command that shows it, what it prints, and what it should print. If you could
   > not show it with a command, write "not shown". No findings is a good answer.

Then end your turn. Each result wakes this chat. Do not ask in between.

## 4. Prove it

Wait for all of them, then go through every finding:

- Join those with the same cause, and keep who found it.
- Read a command before you run it: it comes from another model. Run none that deletes, installs,
  pushes, signs in or changes something outside a temporary folder. Write a harmless one that shows
  the same.
- Run it yourself. The finding is **proved** when you see the wrong result, and when the cause is the
  change: the same command on the commit before is right, or the code says why.
- If it is "not shown", try once to show it with a small test in a temporary folder. If that does not
  work, it is not proved.

Nothing else counts, not that both say it and not that it sounds right.

## 5. Report

Look at `git rev-parse HEAD` and `git status --porcelain` again. If something is different from step 1,
say what, and leave it to the user.

Then, the worst first, for each proved finding: file and line, what goes wrong for whom, the command,
what it printed, who found it. After that one line: how many claims were not proved, and in a few
words which. If nothing was proved, say that, and that this is no proof that the change is right.

Repair nothing unless the user asked for it. After a repair run the commands of the proved findings
again. A second round of helpers is again the user's decision.
