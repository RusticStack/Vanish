# Workflows and scheduled tasks

Both start work without you. A **scheduled task** sends one prompt to an agent at set times. A **workflow** is a file with several steps: commands, agents, questions to you, waiting.

They run in Vanish's server, so the computer must be on. When you quit the app while tasks are planned, Vanish asks: with **Keep running and quit** they go on without the window, with **Stop and quit** nothing starts until you open Vanish again. **Settings → General → Quitting while something runs** answers that for good. The server can also [start with the computer](command-line.md#start-with-the-computer). A [server over SSH](other-computers.md) goes on without the app in any case.

## Scheduled tasks

Go to **Settings → Scheduled tasks** and press **New task**. Choose:

- **Schedule**: **At a time**, **Once**, **Every interval**, or **On webhook**, which runs when another program calls an address.
- **Thread**: **New thread each run**, **One thread, continuing the conversation**, or **One thread, fresh session each run**.
- **Workspace**: a new worktree, the project's own folder, or a checkout you name.
- **Check before a run**: a shell command that runs first. The agent starts only when it ends with 0. This saves your limits when there is nothing to do.

You can also ask an agent to set up a task for you. If you choose **New thread each run** while a task is starting, the change applies to the next run.

If the chat refuses a prompt, the task shows the reason. A missing reply leaves the delivery pending while Vanish checks whether the server accepted it. Wait for the result before starting another run.

A webhook task shows its address after you save it. The prompt can use what was sent: `{{body}}`, `{{body.path}}`, `{{headers.name}}`, `{{query.name}}` or `{{request}}`. Filters and a signature turn away requests you do not want.

## Workflows

Turn on **Workflows** in **Settings → Labs**. The page **Workflows** then has the runs, the questions that wait for you, and the files under **Definitions**.

A workflow is one `.yaml` file in the folder `workflows` of the [data folder](command-line.md), usually `~/.vanish/workflows`. Write it under **Definitions → New file**, in your own editor, or let an agent write it. Saving loads it. When a file has a mistake, the page names the line, and the last good version stays in use.

Unsaved edits stay on this device under **Definitions**, even after you quit. If the server is offline, **Save** or `Ctrl+S` queues that version for the next connection. Editing it again cancels the queued save. Choose **Save** again when the new text is ready.

If someone else changed the file, **Review** shows the version on disk. Copy any lines you need and choose **Keep editing**, or choose **Replace on disk** to save over the version you reviewed. If the file was deleted, **Recreate** writes a new one. **Discard changes** drops your edits. On a phone, find it under **File actions**.

Both the app and the server need to check the file before replacing it. Update an older server before saving. An older app can still create files on a newer server, but it cannot replace them.

A step with an agent can also work on [another of your computers](other-computers.md). Ask an agent to write such a file: it can look up the id that the step needs. The run itself stays on this computer. When the other one cannot be reached as the step begins, the run pauses; once the agent works there, the run waits for it, even if that computer sleeps in between.

A run starts from a trigger in the file, from another workflow, or from an agent: ask one with **Full access** to start it. When a step fails, the run pauses. **Resume** runs only that step again.

If the server stops before it records the result of a command, the run waits for you, even during cleanup. The command might already have changed files, or a program it started might still be running. Check what finished and wait for those programs to exit before choosing **Resume**. This can run the command again.

If you cancel a remote step while the other computer is offline, Vanish remembers the stop request and retries it when the computer is reachable. The step can keep running there until the request arrives.

### Example: fix failing tests at night

```yaml
name: nightly-tests
title: Nightly tests
on:
  daily: { at: "02:00", weekdays: [mon, tue, wed, thu, fri] }
steps:
  - id: tests
    run: npm test
    cwd: C:/code/shop
    timeout: 30m
    allow_failure: true

  - id: fix
    if: ${{ steps.tests.outcome == 'failed' }}
    agent: |
      The tests fail. Find the cause and fix it. The end of the output:
      ${{ steps.tests.error }}
    project: C:/code/shop
    workspace: { type: worktree, baseRef: main }
    runtime_mode: full-access
```

### Example: ask before a release

```yaml
name: release
title: Release ${{ input.tag }}
input:
  type: object
  required: [tag]
  properties: { tag: { type: string } }
asks: { ship: "Release it?" }
concurrency: 1
steps:
  - id: build
    run: cargo build --release
    cwd: C:/code/app

  - id: ok
    ask: Release ${{ input.tag }}?
    choices: [yes, { value: no, require_reason: true }]
    kind: ship
    timeout: 1d

  - if: ${{ steps.ok.output.choice != 'yes' }}
    stop: Not approved

  - id: tag
    run: [git, tag, "${{ input.tag }}"]
    cwd: C:/code/app
```

## The file

| Key | Meaning |
| --- | --- |
| `steps` | The steps, one after another. The only key you must write. |
| `name` | The name of the workflow. Without it, the name of the file. |
| `version` | A number, 1 if missing. Raise it when runs that have started must not see your change. |
| `title`, `tags` | How a run is listed. |
| `input` | A JSON Schema for what a start has to give. |
| `on` | Triggers, see below. |
| `concurrency` | How many runs go on at once. Later ones wait. |
| `resume_after` | When a paused run tries again by itself. `[5m, 20m, 80m]` if missing. A failed agent step or a command with an unknown result waits for you. |
| `asks` | The kinds of questions, each with its name in the list. |
| `result` | What the run gives back. |
| `on_end` | One command that runs however the run ends. |

Lengths of time are `500ms`, `30s`, `5m`, `2h`, `1d` or joined, such as `1h30m`. A key Vanish does not know is a mistake, not ignored.

### Triggers

```yaml
on:
  every: 2h                                     # at least 1m
  daily: { at: "09:00", weekdays: [mon, fri] }  # or daily: "09:00"
  webhook: { name: gh }
```

Write a list instead of a map to use the same kind twice. A daily start that is more than 10 minutes late is skipped.

A webhook starts a run with `input.method`, `input.headers`, `input.query`, `input.body` and, when the body is JSON, `input.json`. Ask an agent for its address. Only programs on that computer and your own devices on Tailscale can call it. The address works like a password. With `key`, two requests that give the same key start one run.

### Steps

A step does one thing. All but `parallel`, `steps`, `set`, `stop` and `skip` need an `id`, which starts with a letter and has only letters, digits, `-` and `_`. A finished step never runs twice, also after a restart.

| Step | What it does |
| --- | --- |
| `run` | Runs a command. As text it goes to a shell; as a list, `[gh, pr, view]`, it does not. |
| `agent` | Gives an agent this task in a chat of its own. |
| `ask` | Asks you. Needs `choices`. |
| `wait` | Waits for a signal: `{ channel: name }`, or `{}` for one sent to this step. |
| `wait_pull_request` | Waits for a pull request, given by address, until `checks`, `merged` or `closed`. |
| `sleep` | Waits this long. |
| `parallel` | Runs its steps at the same time. |
| `steps` | A group of steps that run one after another, such as one entry of `parallel`. |
| `each` | Runs `steps` for every item of a list. The item is `${{ item }}`, or the name in `as`. `max_parallel` is 1 if missing. |
| `repeat` | Runs `steps` up to this many times, until `until` is true. |
| `invoke` | Runs another workflow with `input` and waits for it. `start` does not wait. |
| `signal` | Sends `value` to a waiting run: `{ workflow: name, channel: name }`, or `{ run: id, wait: step }` for one step of one run. |
| `cancel` | Ends another run. |
| `withdraw` | Takes back a question of another run. |
| `set` | Changes the run's `title`, `tags` or `subject`. |
| `stop`, `skip` | Ends this run, with a reason. Lists leave skipped runs out. |

Any step can have `if`, and `pool: { name: builders, limit: 2 }`, which lets only that many steps of all runs work at once.

**Keys of `run`:** `env`, `shell` (`cmd`, `powershell`, `pwsh` or `sh`), `cwd` or `project`, `timeout` (1h if missing), `retry: { times: 3, delay: 2s, backoff: exponential }`, `output: json`, `allow_failure`. The usual shell is `cmd` on Windows and `sh` on Linux. Without `cwd` it runs in the `workflows` folder. Shell text cannot hold `${{ }}`; pass values with `env`, or use the list form. That also keeps text from outside from being run as a command.

**Keys of `agent`:**

- `project`: the folder of a project you added to Vanish. Or `thread`: `${{ steps.fix.thread }}` goes on in the chat of an earlier step, with the model and the rights it has.
- `model`: `{ instanceId: claudeAgent, model: claude-sonnet-5-6 }`. The built-in account ids are `claudeAgent`, `codex`, `antigravity`, `devin` and `grok`. Turn the account on and choose a model it lists on the computer running the workflow. Without it, the project's usual model is used.
- `workspace`: `{ type: root }` for the project's folder, which is the usual one, or `{ type: worktree, baseRef: main }`.
- `runtime_mode`: `approval-required` (Supervised), `auto-accept-edits`, `auto` or `full-access`. Below full access, the run can stand still until you approve something.
- `interaction_mode`: `default` or `plan`.
- `returns`: a JSON Schema for what the agent has to hand in. Later steps read it as `output`.
- `title`, `timeout`, `quiet` and `allow_failure`. With `quiet: 10m`, the agent may answer from a later turn.

**Keys of `ask`:** `choices`, `kind`, `links`, `data` and `timeout`. The answer is in `output.choice` and `output.reason`. After the `timeout` there is no `output`.

### Values

`${{ }}` reads `input`, `run` (`id`, `workflow`, `version`, `key`) and `steps.<id>` with `output`, `outcome` (`done`, `failed`, `timeout`, `skipped`; for `invoke`, how the other run ended), `error` and `thread`. In `on_end` it also reads `end` (`outcome`, `reason`). Only earlier steps can be read.

You can compare with `==`, `!=`, `<`, `<=`, `>`, `>=`, and join with `&&`, `||` and `!`. The functions are `contains`, `starts_with`, `ends_with`, `length`, `lower`, `json` and `to_json`.
