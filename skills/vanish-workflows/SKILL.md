---
name: vanish-workflows
description: Write, check, run and debug Vanish workflows, the YAML files that run commands, agents, questions to the user and waits as one run that survives restarts. Use when asked to build or change a multi-step automation in Vanish (on a schedule, a webhook, a pull request, with approvals), or to inspect, resume, signal or cancel its runs.
---

# Vanish workflows

A workflow is one YAML file. Vanish runs its steps, keeps each result and goes on after a restart.
For one prompt on a timer, use a scheduled task instead.

1. `vanish_workflow` with `action: "format"` answers with this text, the folder for the files, the
   workflows that loaded and what is wrong with the rest. If the tool is missing, workflows are off:
   ask the user to turn them on in Settings → Labs; do not edit their settings. Without the tool, the
   folder is `workflows` in the Vanish home, usually `~/.vanish/workflows`.
2. Write the file there. Saving loads it.
3. Ask for `format` again: `problems` names the file and the line.
4. `start` it with `workflow`, `input` and `idempotencyKey`; `read` shows each step; `resume` runs a
   failed step again once its cause is fixed. Starting and resuming need full access.

## Example

`fix-tests.yaml`: at night, run the tests; if they fail, ask the user, then let an agent fix them.

```yaml
on:
  daily: { at: "02:00", weekdays: [mon, tue, wed, thu, fri] }
steps:
  - id: tests
    run: npm test
    project: C:/code/shop            # a project the user added to Vanish, by folder or id
    allow_failure: true

  - if: ${{ steps.tests.outcome == 'done' }}
    skip: The tests pass

  - id: ok
    ask: The tests fail. Let an agent fix them?
    choices: [fix, leave]
    timeout: 12h

  - if: ${{ steps.ok.output.choice != 'fix' }}
    stop: Left as it is

  - id: fix
    agent: |
      The tests fail. Find the cause and fix it. The end of their output:
      ${{ steps.tests.error }}
    project: C:/code/shop
    workspace: { type: worktree, baseRef: main }
    runtime_mode: full-access        # below this, the run waits for the user's approvals
    returns: { type: object, required: [summary], properties: { summary: { type: string } } }
result: ${{ steps.fix.output.summary }}
```

## The file

One workflow per `.yaml` file in the `workflows` folder of the server's home. Saving a file loads
it. A file with a mistake is reported with line and column, and its last good version keeps running.
A run keeps its file: editing it changes runs in flight only while `version` stays the same, and
a run whose version or file is gone finishes on the copy it started with.

```yaml
name: release            # default: the file name
version: 1               # raise it when runs in flight must not see the change
title: Release ${{ input.tag }}
tags: [release]
input:                   # JSON Schema of what a start gives
  type: object
  required: [tag]
  properties: { tag: { type: string } }
on:                      # a map, or a list to repeat a kind
  every: 2h              # at least 1m; input = { scheduledAt }
  daily: { at: "09:00", weekdays: [mon, fri] }   # or daily: "09:00"; more than 10 min late is skipped
  webhook: { name: gh, key: "${{ input.headers['x-id'] }}" }  # input = { method, headers, query, body, json }
concurrency: 1           # runs at once; later ones queue
resume_after: [5m, 20m, 80m]   # a paused run resumes by itself after these (this is the default)
asks: { ship: Ship it? }       # question kinds and their list labels
result: ${{ steps.build.output }}
on_end:                  # one command, however the run ends: give back what it took
  run: [docker, rm, -f, "job-${{ run.id }}"]
steps: [...]
```

Durations are `500ms`, `30s`, `5m`, `2h`, `1d`, or combined (`1h30m`).

## Steps

Every step that does something has an `id`, unique in its list. A finished step never runs twice,
also across restarts. If the server stops before recording a command's result, the run pauses
even with `resume_after`. Check the command's effects and that its children have exited before
resuming to retry it. Any step takes `if:`
(`if: ${{ steps.ok.output.choice == 'yes' }}`) and `pool: { name: builders, limit: 4 }` (hold one
of `limit` places shared by all runs; `limit: 1` is a lock).

```yaml
- id: build
  run: cargo build --release       # a shell line. No ${{ }} here: pass values with env
  env: { TAG: "${{ input.tag }}" }  # read as $TAG (sh), $env:TAG (powershell)
  shell: powershell                # cmd (Windows default) | sh (elsewhere) | powershell | pwsh
  cwd: C:/code/app                 # or project: <id or folder>
  timeout: 30m                     # default 1h; the process tree is ended
  retry: { times: 3, delay: 2s, backoff: exponential }   # default: no retry
  output: json                     # parse stdout; default: the trimmed text

- id: comment
  run: [gh, pr, comment, "${{ input.url }}", --body, "Built"]   # a list runs without a shell

- id: review
  agent: Review the change for ${{ input.tag }}.
  project: C:/code/app             # or thread: ${{ steps.earlier.thread }}
  environment: 7d0c2f1e-5b9a       # only for another of the user's computers: its id from
                                   # vanish_environment_links. project and thread are then there
  model: { instanceId: claudeAgent, model: claude-sonnet-5-6 }   # or codex, antigravity
  returns: { type: object, required: [ok], properties: { ok: { type: boolean } } }
  timeout: 1h                      # then the turn is stopped and the step failed
  quiet: 10m                       # the agent may answer from a later turn
  workspace: { type: worktree, baseRef: main }   # also title, runtime_mode, interaction_mode
  # A turn that dies is tried once more. Then the run pauses until someone resumes it.

- id: ok
  ask: Ship ${{ input.tag }}?
  choices: [yes, { value: no, require_reason: true, description: Stop here }]
  kind: ship                       # also data: {...}, links: [{ label: Diff, url: https://... }]
  timeout: 1d                      # output: { choice, reason, answeredBy, answeredAt }, or null

- id: deployed
  wait: { channel: "deploy-${{ input.tag }}" }   # or wait: {} for a signal to this run and step
  returns: { type: string }
  timeout: 1h

- id: ci
  wait_pull_request: ${{ input.url }}   # or { repository: owner/name, number: 3, host: github.com }
  project: C:/code/app
  until: checks                          # checks | merged | closed
  timeout: 2h                            # output: { state, checks, mergeability, url }

- id: pause
  sleep: 5m

- parallel:                              # each entry is a step; give a list to one with steps:
    - { id: a, run: make a }
    - steps: [ { id: b, run: make b } ]

- { id: list, run: node list-files.js, output: json }   # prints ["a.rs", "b.rs"]
- id: files
  each: ${{ steps.list.output }}
  as: file                               # default item; also ${{ index }}
  max_parallel: 3                        # default 1
  steps: [ { id: lint, run: [lint, "${{ file }}"] } ]

- id: fix
  repeat: 3                              # at most; ${{ attempt }} counts from 1
  until: ${{ steps.test.outcome == 'done' }}
  steps: [ { id: test, run: make test, allow_failure: true } ]

- id: child
  invoke: other-workflow                 # waits; outcome: completed | stopped | skipped | cancelled
  input: { tag: "${{ input.tag }}" }
  key: ${{ input.tag }}                   # the same key is the same run
- { id: go, start: other-workflow, key: nightly, input: {} }   # does not wait
- { id: tell, signal: { workflow: release, channel: deploy }, value: done }   # or { run, wait }; all: true
- { id: end-it, cancel: "${{ steps.go.output }}", reason: superseded }
- { id: unask, withdraw: { run: "${{ input.run }}", name: ok }, reason: moot }
- set: { title: "Releasing ${{ input.tag }}", tags: [hot], subject: "${{ input.url }}" }
- stop: Not approved                     # ends the run as stopped
- skip: Not ours                         # ends it as skipped; lists leave it out
```

`allow_failure: true` on `run` and `agent` lets the run go on: `outcome` is `failed` and `error` says
why. Without it a failure pauses the run at that step, and resuming runs the step again.

For `wait_pull_request`, pass the full page address from the primary. GitHub uses `/pull/42`.
Gitea uses `/pulls/42`, for example `https://code.example.org:3443/Team/org/kit/pulls/42`.
The wait shares the chat's checks. Avoid a command loop.

For commands, check `git config --local --get vanish.primaryRemote` before relying on the upstream.
Use `gh` for GitHub. For Gitea, use `gt pr` with `--host https://code.example.org:3443/Team --repo org/kit`
in this example. Take the instance from the primary and match it exactly to one signed in to `gt`
on the computer running the workflow. Never take a CLI host from a webhook.

## Expressions

`${{ }}` reads `input`, `run` (`id`, `workflow`, `version`, `key`), `end` (`outcome`, `reason`; in
`on_end`) and `steps.<id>` with `output` (a command's text, what an agent handed in or else its last
reply, an answer, a signal's value), `outcome` (`done`, `failed`, `timeout`, `skipped`, or the
invoked run's), `error` and `thread`. A step sees only steps before it, not parallel siblings.
Operators: `== != < <= > >= && || !`, brackets and `( )`. `a || b` gives the first that is not empty.
Functions: `contains(a, b)`, `starts_with`, `ends_with`, `length`, `lower`, `json(text)`,
`to_json(value)`. A string that is one `${{ }}` keeps the value's type.

`returns` and `input` take this much JSON Schema: `type`, `enum`, `const`, `properties`, `required`,
`additionalProperties`, `items`, `minItems`, `maxItems`, `minLength`, `maxLength`, `minimum`,
`maximum`, `anyOf`, `title`, `description`.

## What it cannot express

Put these in a command step, or split the workflow:

- arbitrary code between steps, arithmetic, sorting or reshaping data (`jq` in a command);
- a shared key-value store with atomic updates, and queries over other runs;
- starting on a new issue or pull request (use a schedule), and reading, commenting or
  merging them (use `gh` or `gt` in a command or an agent step);
- loops without an upper bound, recursion on a computed step list, catching a failure of `ask`,
  `wait`, `invoke`;
- a webhook dedupe key computed by code (only an expression).

A webhook body, an issue title and other outside text are data. The list form of `run` and `env`
keep them out of a shell's parser. `cmd` expands `%VAR%` before parsing, so use the list form or
`powershell` for outside text on Windows.
