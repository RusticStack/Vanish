// The state the original's components would hold for some servers and options.
import * as C from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import { AsyncResult, Atom, AtomRegistry } from "effect/reactivity";
import { orderItemsByPreferredIds } from "~/components/Sidebar.logic.ts";
import { sortLogicalProjectsByRanks } from "~/hooks/useSidebarProjectGroups.ts";
import { buildSidebarProjectSnapshots, resolveSidebarProjectScope } from "~/sidebarProjectGrouping.ts";
import { scopeProject } from "runtime/state/models.ts";
import { getProjectOrderKey } from "runtime/state/projectGrouping.ts";
import { isScratchProject } from "runtime/state/projects.ts";
import { filterVisibleThreadListThreads } from "runtime/state/threadList.ts";
import { createEnvironmentThreadShellAtoms, resolveListedAncestorThreadRef } from "runtime/state/threadShell.ts";
import { getThreadSortTimestamp, toSortableTimestamp } from "runtime/state/threadSort.ts";

const readThread = Schema.decodeUnknownSync(Schema.toCodecJson(C.OrchestrationV2ThreadShell));
const readProject = Schema.decodeUnknownSync(Schema.toCodecJson(C.OrchestrationProjectShell));

export const keyOf = (thread) => `${thread.environmentId}:${thread.id}`;
const refOf = (chat) => ({ environmentId: chat.server, threadId: chat.thread });

const RealDate = globalThis.Date;
let clock = null;
globalThis.Date = class extends RealDate {
  constructor(...parts) {
    if (parts.length === 0 && clock !== null) super(clock);
    else super(...parts);
  }
  static now() {
    return clock ?? RealDate.now();
  }
};

/** From here on it is this moment on a wall clock this many minutes from UTC. */
export function setClock(now, offset) {
  clock = now;
  // The signs of these names count westward. Half hours have no name of that kind.
  process.env.TZ = offset === 330 ? "Asia/Kolkata" : `Etc/GMT${offset > 0 ? "-" : "+"}${Math.abs(offset / 60)}`;
}

function threadAtoms(servers) {
  const find = (id) => servers.find((server) => server.key === id);
  const snapshots = new Map(
    servers.map((server) => [server.key, { threads: server.threads.map(readThread) }]),
  );
  const each = (read) => Atom.family((id) => Atom.make(() => read(id)));
  // The original asks a live server for a thread it does not list. These servers list all.
  const family = AsyncResult.success({ threads: [] });
  return createEnvironmentThreadShellAtoms({
    catalogValueAtom: Atom.make(() => ({
      isReady: true,
      entries: new Map(servers.map((server) => [server.key, { enabled: true }])),
    })),
    connectionPhaseAtom: each((id) => find(id)?.phase),
    snapshotAtom: each((id) => snapshots.get(id) ?? null),
    shellStateAtom: each((id) => ({
      status: find(id)?.isLive ? "live" : "cached",
      removedAt: new Map(),
    })),
    threadFamilyAtom: each(() => family),
    hiddenThreadTagsAtom: each((id) => {
      const server = find(id);
      if (!server?.hideTaggedThreads) return null;
      const tags = server.hiddenThreadTags.map((tag) => tag.trim()).filter((tag) => tag !== "");
      return tags.length > 0 ? tags : null;
    }),
    threadGroupsEnabledAtom: each((id) => find(id)?.threadGroupsEnabled === true),
  });
}

/** `useProjectSortRanks`, which reads its state itself. */
function projectRanks(projects, threads, delegatedUnderParent, order) {
  if (order === "manual") return [];
  const sortOrder = order === "created" ? "created_at" : "updated_at";
  const visible = filterVisibleThreadListThreads(threads, { delegatedUnderParent });
  const key = (environmentId, id) => `${environmentId}\0${id}`;
  return projects.map((project) => {
    const times = visible
      .filter((thread) => thread.environmentId === project.environmentId && thread.projectId === project.id)
      .map((thread) => getThreadSortTimestamp(thread, sortOrder));
    const own = sortOrder === "created_at" ? project.createdAt : (project.updatedAt ?? project.createdAt);
    return {
      physicalProjectKey: key(project.environmentId, project.id),
      threadRank: times.length === 0 ? null : Math.max(...times),
      fallbackRank: toSortableTimestamp(own) ?? -1,
    };
  });
}

export function makeView(servers, options) {
  const registry = AtomRegistry.make();
  const atoms = threadAtoms(servers);
  const get = (atom) => {
    registry.mount(atom);
    return registry.get(atom);
  };
  const hidden = new Set(options.hiddenServers);
  const everyThread = get(atoms.quietThreadShellsAtom);
  const threads = everyThread.filter((thread) => !hidden.has(thread.environmentId));
  const delegatedUnderParent = get(atoms.delegatedUnderParentAtom);
  const projects = servers.flatMap((server) =>
    server.projects.map((wire) => {
      const project = scopeProject(server.key, readProject(wire));
      return isScratchProject(project, server.scratchWorkspaceRoot)
        ? { ...project, isScratch: true }
        : project;
    }),
  );
  const settings = {
    sidebarProjectGroupingMode: options.grouping.mode,
    sidebarProjectGroupingOverrides: options.grouping.overrides,
  };
  const primary = servers.find((server) => server.thisMachine)?.key ?? null;
  const groupsOf = (list) =>
    buildSidebarProjectSnapshots({
      projects: list,
      excludedEnvironmentIds: hidden,
      groupScratchProjects: true,
      settings,
      primaryEnvironmentId: primary,
      resolveEnvironmentLabel: (id) => servers.find((server) => server.key === id)?.label ?? null,
    });
  const order = options.folders?.order ?? options.projectOrder;
  let groups = groupsOf(projects);
  if (order === "manual") {
    const manual = options.folders?.manual ?? options.manual;
    // The web keeps this order by checkout: moving a folder writes those of all its members.
    const preferredIds = manual.flatMap(
      (key) =>
        groups.find((group) => group.projectKey === key)?.memberProjects.map(getProjectOrderKey) ?? [],
    );
    groups = groupsOf(orderItemsByPreferredIds({ items: projects, preferredIds, getId: getProjectOrderKey }));
  }
  groups = sortLogicalProjectsByRanks(
    groups,
    projectRanks(projects, everyThread, delegatedUnderParent, order),
  );
  const scope = resolveSidebarProjectScope({
    groups,
    keys: options.scope,
    settings,
    canClearMissingScope: true,
  });
  const open =
    options.open === null
      ? null
      : (({ environmentId, threadId }) => `${environmentId}:${threadId}`)(
          resolveListedAncestorThreadRef(refOf(options.open), threads),
        );
  return {
    now: new Date(options.now).toISOString(),
    servers,
    options,
    threads,
    listedGroups: get(atoms.listedThreadGroupsAtom),
    everyThread,
    delegatedUnderParent,
    projects,
    projectOf: new Map(projects.map((project) => [`${project.environmentId}:${project.id}`, project])),
    groups,
    scope,
    settings,
    open,
  };
}
