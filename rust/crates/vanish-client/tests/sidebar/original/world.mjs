// Random servers, projects and threads as the servers would send them. The values are few and close
// together, so that threads tie, share groups and point at each other.
import { INDEFINITE_SNOOZE_UNTIL } from "@t3tools/contracts";
import { activeOrderKeyAt } from "runtime/state/threadSort.ts";
import { generateSpreadPinOrderKeys } from "@t3tools/shared/pinOrderKey";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const WORDS = [
  "fix", "add", "sidebar", "scroll", "Login", "API", "retry", "cache", "the", "of", "Rust", "port",
  "search", "rank", "crash", "on", "start", "tests", "flaky", "CI", "worker-pool", "v2", "drag",
  "drop", "menu", "color", "token", "limits", "README", "queue", "sync", "2x", "faster", "build",
];
const REPOSITORIES = ["acme/app", "acme/API-server", "octo/tools", "zed/site"];
const FOLDERS = ["app", "API-server", "tools", "site", "app-2", "Notes", "b_side", "A side"];
const ACCOUNTS = ["claude", "codex", "claude-work", "antigravity"];
const PHASES = [
  [80, "connected"], [5, "connecting"], [5, "reconnecting"], [4, "offline"], [2, "available"],
  [2, "error"], [2, "unsupported"],
];
const ICONS = [
  { kind: "emoji", emoji: "🚀" },
  { kind: "lucide", name: "rocket", color: "blue" },
  { kind: "monogram", text: "AB", color: "red" },
];
export const GROUPS = [
  { id: "g-one", name: "Release" },
  { id: "g-two", name: "bugs" },
  { id: "G_three", name: "Refactor 2" },
];

const iso = (at) => new Date(at).toISOString();

export function titleOf(random) {
  const words = Array.from({ length: random.between(1, 6) }, () => random.pick(WORDS));
  return words.join(random.is(5) ? "_" : " ");
}

function pullRequest(random, now, repository, number, all) {
  const linkedAt = now - random.between(1, 60) * 3 * HOUR;
  const state = random.weighted([[60, "open"], [28, "merged"], [12, "closed"]]);
  const ended = linkedAt + random.between(-4, 8) * HOUR;
  return {
    host: random.is(90) ? "github.com" : "GitHub.com",
    repository: random.is(92) ? repository : repository.toUpperCase(),
    number,
    url: `https://github.com/${repository}/pull/${number}`,
    source: random.weighted([[40, "created"], [25, "agent"], [15, "manual"], [10, "stack"], [10, "stack-dismissed"]]),
    linkedAt: iso(linkedAt),
    snapshot: random.is(85)
      ? {
          state,
          title: titleOf(random),
          headBranch: `feature-${number}`,
          baseBranch: random.is(45) ? `feature-${random.pick(all)}` : "main",
          isDraft: random.is(25),
          updatedAt: random.is(90) ? iso(linkedAt + random.between(0, 9) * HOUR) : null,
          syncedAt: iso(now - HOUR),
          ...(state === "open" ? {} : { closedAt: iso(ended) }),
          ...(state === "merged" ? { mergedAt: random.is(80) ? iso(ended) : null } : {}),
        }
      : null,
    stack: random.is(18)
      ? {
          kind: "native",
          id: random.pick(["s1", "s1", "s2"]),
          number: 1,
          url: `https://github.com/${repository}/pull/1`,
          base: "main",
          layers: random
            .some(all, 75)
            .map((layer) => ({ number: layer, headBranch: `feature-${layer}`, state: "open" })),
        }
      : null,
  };
}

function pullRequests(random, now) {
  if (!random.is(35)) return [];
  const numbers = random.some([3, 12, 41, 128, 129, 130], 38);
  const repository = random.pick(REPOSITORIES);
  return numbers.map((number) =>
    pullRequest(random, now, random.is(90) ? repository : random.pick(REPOSITORIES), number, numbers),
  );
}

function background(random, now) {
  if (!random.is(14)) return [];
  return Array.from({ length: random.between(1, 3) }, (_, at) => ({
    kind: random.weighted([[50, "subagent"], [30, "command"], [10, "monitor"], [10, "background_task"]]),
    taskId: `task-${at}`,
    ...(random.is(30) ? { awaited: true } : {}),
    ...(random.is(25)
      ? {
          needsUserAction: true,
          ...(random.is(80) ? { needsUserActionAt: iso(now - random.between(1, 40) * 15 * MINUTE) } : {}),
        }
      : {}),
  }));
}

/** What the thread did last. Nothing ends within seconds of `now`: that rule has its own test. */
function activity(random, now) {
  const status = random.weighted([
    [46, "completed"], [14, "running"], [5, "idle"], [9, "failed"], [4, "waiting"], [2, "starting"],
    [2, "preparing"], [2, "queued"], [8, "interrupted"], [4, "cancelled"], [2, "rolled_back"],
  ]);
  const isLive = ["running", "waiting", "starting", "preparing", "queued"].includes(status);
  const requested = now - random.between(1, 90) * 20 * MINUTE - (random.is(50) ? 0 : random.between(1, 999));
  const started = requested + random.between(0, 3) * MINUTE;
  const completed = Math.min(started + random.between(1, 30) * MINUTE, now - 30_000);
  const hasRun = random.is(93);
  const run = hasRun ? `run-${random.id()}` : null;
  const activityStatus =
    isLive && status !== "queued" && random.is(60)
      ? status
      : random.is(4)
        ? random.pick(["preparing", "starting", "running", "waiting"])
        : null;
  return {
    status,
    latestRunId: run,
    ...(random.is(4) ? {} : { latestRunRequestedAt: hasRun ? iso(requested) : null }),
    ...(random.is(4) ? {} : { latestRunStartedAt: hasRun && random.is(94) ? iso(started) : null }),
    ...(random.is(4)
      ? {}
      : { latestRunCompletedAt: hasRun && !isLive && random.is(95) ? iso(completed) : null }),
    latestRunStopRequested: false,
    ...(random.is(8) ? { latestRunQuiet: random.is(70) } : {}),
    activeRunId: isLive && random.is(92) ? run : random.is(3) ? "run-other" : null,
    ...(random.is(20)
      ? {}
      : { activityRunStartedAt: activityStatus === null ? null : iso(started + 1_000) }),
    ...(random.is(10) && activityStatus === null ? {} : { activityRunStatus: activityStatus }),
    ...(random.is(12) ? { blockedOnThreadWait: random.is(80) } : {}),
    lastError: status === "failed" ? "It broke" : null,
    lastErrorClass:
      status === "failed" ? random.pick(["usage_limit", "provider_error", "unknown", null]) : null,
    latestUserMessageAt: random.is(5)
      ? null
      : iso(random.is(8) ? now + random.between(-150, 130) * 1_000 : requested + random.between(-2, 2) * MINUTE),
    ...(random.is(20)
      ? {}
      : { latestUserAuthoredMessageAt: random.is(6) ? null : iso(requested - random.between(0, 4) * 10 * MINUTE) }),
    times: { requested, completed },
  };
}

function snooze(random, now) {
  if (!random.is(18)) return random.is(50) ? {} : { snoozedUntil: null, snoozedAt: null };
  const at = now - random.between(1, 40) * 30 * MINUTE;
  const until = random.weighted([
    [55, now + random.between(1, 8) * 30 * MINUTE],
    [30, now - random.between(0, 20) * 20 * MINUTE],
    [15, null],
  ]);
  return {
    snoozedUntil: until === null ? INDEFINITE_SNOOZE_UNTIL : iso(until),
    snoozedAt: random.is(95) ? iso(at) : null,
  };
}

function lineage(random, id, above) {
  const root = { parentThreadId: null, relationshipToParent: null, rootThreadId: id };
  if (above.length === 0 || !random.is(22)) return root;
  const parent = random.is(96) ? random.pick(above) : "gone";
  const child = { parentThreadId: parent, rootThreadId: parent };
  return random.weighted([
    [50, { ...child, relationshipToParent: "subagent" }],
    [20, { ...child, relationshipToParent: "fork", sideChat: true }],
    [25, { ...child, relationshipToParent: "fork" }],
    [5, { ...root, workflowStep: true }],
  ]);
}

function placement(random, now, world) {
  const key = (keys) => (random.is(75) ? random.pick(keys) : null);
  const settled = random.weighted([[26, "settled"], [7, "active"], [67, null]]);
  const orderedAt = now - random.between(0, 60) * 25 * MINUTE;
  return {
    archivedAt: random.is(6) ? iso(now - DAY) : null,
    settledOverride: settled,
    settledAt: settled === "settled" && random.is(92) ? iso(now - random.between(1, 90) * 50 * MINUTE) : null,
    ...(random.is(12) ? { unsettledAt: iso(now - random.between(1, 60) * 40 * MINUTE) } : {}),
    ...snooze(random, now),
    ...(random.is(18)
      ? {
          pinnedAt: iso(now - random.between(1, 30) * 2 * HOUR),
          pinOrderKey: key(world.pinKeys),
        }
      : random.is(50)
        ? {}
        : { pinnedAt: null, pinOrderKey: null }),
    ...(random.is(25)
      ? {
          activeOrderKey: random.is(70)
            ? activeOrderKeyAt(orderedAt - random.between(-2, 30) * 10 * MINUTE)
            : random.pick(world.activeKeys),
          activeOrderAt: random.is(90) ? iso(orderedAt) : null,
        }
      : {}),
  };
}

function thread(random, now, world, server, above) {
  const id = `${random.id()}-${above.length}`;
  const { times, ...work } = activity(random, now);
  const created = times.requested - random.between(0, 50) * 30 * MINUTE;
  const account = random.pick(ACCOUNTS);
  const own = lineage(random, id, above);
  const others = world.servers.filter((other) => other !== server && other.threads.length > 0);
  const other = random.is(12) && others.length > 0 ? random.pick(others) : null;
  const group = random.pick(GROUPS);
  const project = random.is(97) && server.projects.length > 0 ? random.pick(server.projects).id : "gone";
  const repository = random.pick(REPOSITORIES);
  return {
    createdBy: random.is(85) ? "user" : "agent",
    creationSource: random.weighted([[80, "web"], [10, "mcp"], [10, "provider"]]),
    id,
    projectId: project,
    title: titleOf(random),
    providerInstanceId: account,
    modelSelection: { instanceId: random.is(90) ? account : random.pick(ACCOUNTS), model: "opus" },
    runtimeMode: "full-access",
    interactionMode: random.is(15) ? "plan" : "default",
    branch: random.is(60) ? `t3/${random.pick(WORDS)}-${random.pick(WORDS)}` : null,
    worktreePath: random.is(30) ? `/work/trees/${random.pick(WORDS)}` : null,
    pullRequests: pullRequests(random, now),
    ...(random.is(12)
      ? {
          branchPullRequest: random.is(85)
            ? {
                projectId: project,
                repository,
                number: 41,
                url: `https://github.com/${repository}/pull/41`,
              }
            : null,
        }
      : {}),
    lineage: own,
    forkedFrom: null,
    activeProviderThreadId: null,
    ...(other !== null && random.is(60)
      ? {
          delegatedFrom: {
            environmentId: other.key,
            threadId: random.is(94) ? random.pick(other.threads).id : "gone",
            title: "Elsewhere",
          },
        }
      : {}),
    ...(other !== null && random.is(40)
      ? {
          handoff: {
            state: "departed",
            handoffId: "h1",
            environmentId: other.key,
            label: other.label,
            threadId: random.is(75) ? random.pick(other.threads).id : "gone",
          },
        }
      : {}),
    ...work,
    lastErrorCode: null,
    usageLimitResetAt: null,
    pendingRuntimeRequest: random.is(12)
      ? {
          id: "request-1",
          kind: random.pick(["user_input", "user_input", "command", "permission", "auth_refresh"]),
          createdAt: iso(now - random.between(1, 40) * 15 * MINUTE),
          ...(random.is(20) ? { userOnly: random.is(80) } : {}),
        }
      : null,
    latestVisibleMessage: null,
    hasActionableProposedPlan: random.is(15),
    pendingBackgroundTasks: background(random, now),
    ...(random.is(10) ? { runningSubagentCount: random.between(0, 4) } : {}),
    providerInstanceHistory: random.some(ACCOUNTS, 25),
    goal: random.is(10)
      ? { objective: "Ship it", status: random.pick(["active", "active", "paused", "complete"]) }
      : null,
    itemCount: 3,
    visibleItemCount: 3,
    createdAt: iso(created),
    updatedAt: iso(times.completed + random.between(0, 3) * MINUTE),
    ...placement(random, now, world),
    limitRecovery: null,
    autoSettleDisabledAt: null,
    ...(random.is(12) ? { tags: random.some(["later", "chore", "Hidden"], 50) } : {}),
    ...(random.is(30)
      ? { group: random.is(94) ? { ...group, ...(random.is(25) ? { icon: random.pick(ICONS) } : {}) } : null }
      : {}),
    ...(random.is(10)
      ? {}
      : {
          lastVisitedAt: random.is(8)
            ? null
            : iso(times.completed + random.between(-6, 6) * 7 * MINUTE),
        }),
    opens: null,
    titleRegeneration: random.is(4) ? { requestId: "c1", startedAt: iso(now) } : null,
    lastTitleRegeneration: null,
    deletedAt: null,
  };
}

function project(random, now, at) {
  const name = random.pick(FOLDERS);
  const repository = random.pick(REPOSITORIES);
  const windows = random.is(35);
  const root = windows ? `C:\\Work\\${name}` : `/home/dev/${name}`;
  const inside = random.is(20);
  const changed = now - random.between(1, 300) * HOUR;
  return {
    id: `p-${random.id()}-${at}`,
    title: inside ? "docs" : name,
    hasCustomTitle: random.is(12),
    workspaceRoot: inside ? `${root}${windows ? "\\" : "/"}docs` : root,
    repositoryIdentity: random.is(70)
      ? {
          canonicalKey: `github.com/${repository.toLowerCase()}`,
          locator: {
            source: "git-remote",
            remoteName: "origin",
            remoteUrl: `https://github.com/${repository}.git`,
          },
          rootPath: windows ? root.replaceAll("\\", "/") : root,
          displayName: repository,
          provider: "github",
          owner: repository.split("/")[0],
          name: repository.split("/")[1],
        }
      : null,
    defaultModelSelection: null,
    faviconPath: random.is(20) ? "public/favicon.svg" : null,
    projectIcon: random.is(20) ? random.pick(ICONS) : null,
    scripts: [],
    trackedFolders: [],
    pinnedAt: random.is(18) ? iso(changed) : null,
    archivedAt: random.is(10) ? iso(changed) : null,
    createdAt: iso(changed - random.between(0, 90) * DAY),
    updatedAt: iso(changed),
  };
}

/** Threads carry the wire shape; the keys of servers are also their environment ids. */
export function makeWorld(random, now, { threads = 40 } = {}) {
  const world = {
    servers: [],
    pinKeys: generateSpreadPinOrderKeys(6),
    activeKeys: [HOUR, 2 * HOUR, 9 * HOUR].map((ago) => activeOrderKeyAt(now - ago)),
  };
  const count = random.weighted([[45, 1], [35, 2], [20, 3]]);
  for (let at = 0; at < count; at += 1) {
    const server = {
      key: ["env-b", "env-a", "Env-C"][at],
      label: ["Desk", "server box", "Laptop"][at],
      thisMachine: at === 0 && random.is(85),
      phase: random.weighted(PHASES),
      isLive: random.is(85),
      threadGroupsEnabled: random.is(80),
      hideTaggedThreads: random.is(25),
      hiddenThreadTags: random.some(["later", " Hidden ", "chore", " "], 45),
      scratchWorkspaceRoot: random.is(50) ? `/home/dev/${random.pick(FOLDERS)}` : null,
      projects: [],
      threads: [],
    };
    world.servers.push(server);
    server.projects = Array.from({ length: random.between(random.is(4) ? 0 : 1, 6) }, (_, place) =>
      project(random, now, place),
    );
    const size = random.is(5) ? 0 : random.between(1, threads);
    for (let place = 0; place < size; place += 1) {
      server.threads.push(
        thread(random, now, world, server, server.threads.map((above) => above.id)),
      );
    }
  }
  // An earlier server's thread can also have moved to, or come from, a later one.
  const [first, second] = world.servers;
  if (second !== undefined && first.threads.length > 0 && second.threads.length > 0) {
    for (const moved of random.some(first.threads, 5)) {
      moved.handoff = {
        state: "departed",
        handoffId: "h2",
        environmentId: second.key,
        label: second.label,
        threadId: random.pick(second.threads).id,
      };
    }
    for (const task of random.some(first.threads, 5)) {
      task.delegatedFrom = {
        environmentId: second.key,
        threadId: random.pick(second.threads).id,
        title: "Elsewhere",
      };
    }
  }
  return world.servers;
}
