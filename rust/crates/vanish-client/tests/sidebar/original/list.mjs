// The rows of Sidebar.tsx, as our list names them.
import { groupSidebarThreadsByProject, resolveSidebarFolderDot, resolveWorkingStartedAt } from "~/components/Sidebar.logic.ts";
import { resolveHeadingStatus, sidebarOutlines } from "~/components/sidebar/SidebarThreadGroup.tsx";
import { resolveSidebarThreadStatus } from "~/components/sidebar/SidebarThreadRow.tsx";
import { resolveThreadProviderStack } from "runtime/state/models.ts";
import { isSubfolderOfRepositoryGroup, pickableProjectGroups } from "runtime/state/projectGrouping.ts";
import { threadGroupPullRequestCount } from "runtime/state/threadGroups.ts";
import { createInboxReturnTracker } from "runtime/state/threadInbox.ts";
import { deriveThreadListShelves, partitionThreadList, PROJECT_FOLDER_PREVIEW_COUNT } from "runtime/state/threadList.ts";
import { canSnooze, threadWokeAt } from "runtime/state/threadSettled.ts";
import { resolveSettledThreadTimestamp, resolveThreadActivityTimestamp } from "runtime/state/threadSort.ts";
import { shouldRecedeThreadListRow } from "runtime/state/threadStatus.ts";
import { resolveThreadCurrentPullRequestLink, resolveThreadPullRequestBadge } from "runtime/threadPullRequests.ts";
import { keyOf } from "./view.mjs";

/** The words of a status, whatever hint for translators comes with them. */
const plain = (first) => (Array.isArray(first) ? first[0] : (words) => words[0]);
const STATUS = {
  "Setting up": "preparing",
  "Needs you": "action",
};
const at = (iso) => (iso === null || iso === undefined ? null : Date.parse(iso));

export function sectionsOf(view) {
  const { options, threads } = view;
  const workingShelfEnabled = options.workingShelf && options.folders === null;
  const inbox = createInboxReturnTracker().observe(workingShelfEnabled ? threads : null);
  const partition = partitionThreadList({
    threads,
    now: view.now,
    scopedProjectKeys: view.scope.scopedProjectKeys,
    delegatedUnderParent: view.delegatedUnderParent,
    workingShelfEnabled,
    sortActiveBySend: options.folders !== null,
    isWorking: inbox.isWorking,
    inboxReturnAt: inbox.returnedAt,
  });
  const shelves = deriveThreadListShelves({
    ...partition,
    workingShelfExpanded: options.workingOpen,
    snoozedShelfExpanded: options.snoozedOpen,
    settledShelfExpanded: options.settledOpen,
    workingRouteThreadKey: view.open,
    parkedRouteThreadKey: view.open,
    settledLimit: options.settledShown,
  });
  return { ...partition, ...shelves, workingShelfEnabled, inboxReturnAt: inbox.returnedAt };
}

export function outlinesOf(view, sections) {
  const { options } = view;
  const outlines = sidebarOutlines(
    [
      ["pinned", sections.pinnedThreads],
      ["active", options.folders === null ? sections.activeThreads : []],
      ["working", options.workingOpen ? sections.visibleWorkingThreads : []],
      ["snoozed", options.snoozedOpen ? sections.visibleSnoozedThreads : []],
      ["settled", options.settledOpen ? sections.renderedSettledThreads : []],
    ],
    new Set(options.toggledGroups),
    view.open,
    sections.settledThreads,
    view.threads,
  );
  return outlines;
}

function foldersOf(view, sections) {
  const { folders } = view.options;
  if (folders === null) return null;
  const scoped = view.scope.projectGroups;
  const groups =
    scoped.length === 0
      ? [...pickableProjectGroups(view.groups), ...view.groups.filter((group) => group.archived)]
      : scoped;
  const keepEmpty = (group) => scoped.length > 0 || (group.pinned && !group.archived);
  return groupSidebarThreadsByProject(groups, sections.activeThreads, keepEmpty).map((folder) => {
    const collapsed = folders.collapsed.includes(folder.group.projectKey);
    const showAll = !collapsed && folders.shownAll.includes(folder.group.projectKey);
    const previewCount = collapsed ? 0 : PROJECT_FOLDER_PREVIEW_COUNT;
    const tail = folder.threads.slice(previewCount);
    const hidden = tail.filter((thread) => keyOf(thread) !== view.open);
    const listsAll = showAll || hidden.length === 0;
    return {
      group: folder.group,
      collapsed,
      threads: listsAll
        ? folder.threads
        : [
            ...folder.threads.slice(0, previewCount),
            ...tail.filter((thread) => keyOf(thread) === view.open),
          ],
      hidden: listsAll ? [] : hidden,
      canShowLess: showAll && hidden.length > 0,
    };
  });
}

function pullRequestsOf(thread) {
  const link = resolveThreadCurrentPullRequestLink(thread.pullRequests ?? []) ?? null;
  const badge = resolveThreadPullRequestBadge(thread.pullRequests);
  const shown = link ?? thread.branchPullRequest ?? null;
  if (shown === null) return null;
  return {
    number: shown.number,
    url: shown.url,
    count: badge === null ? 1 : badge.kind === "stack" ? badge.layers : badge.others + 1,
    state: badge?.state ?? "open",
    stacked: badge?.kind === "stack",
  };
}

function threadRow(view, thread, section, look, outline) {
  const { options, servers } = view;
  const wokeAt = threadWokeAt(thread, { now: view.now });
  const { status, topStatus, isWoke, isUnread } = resolveSidebarThreadStatus(
    thread,
    thread.lastVisitedAt ?? undefined,
    wokeAt,
    plain,
  );
  const open = keyOf(thread) === view.open;
  const group = view.groups.find((group) =>
    group.memberProjectRefs.some(
      (ref) => ref.environmentId === thread.environmentId && ref.projectId === thread.projectId,
    ),
  );
  const own = view.projectOf.get(`${thread.environmentId}:${thread.projectId}`);
  const project = own?.isScratch ? undefined : group;
  const server = servers.find((server) => server.key === thread.environmentId);
  const since =
    status === "preparing" || status === "working"
      ? resolveWorkingStartedAt(thread)
      : status === "waiting"
        ? (thread.latestRun?.completedAt ?? null)
        : null;
  return {
    kind: "thread",
    key: keyOf(thread),
    look,
    section,
    title: thread.title,
    retitling: thread.titleRegeneration != null,
    project: project?.projectKey ?? null,
    projectTitle:
      project === undefined
        ? null
        : isSubfolderOfRepositoryGroup(project.projectKey, own)
          ? own.title
          : project.displayName,
    serverLabel: servers.length > 1 ? server.label : null,
    thisMachine: server.thisMachine,
    branch: thread.branch,
    inWorktree: thread.worktreePath !== null,
    accounts: [...resolveThreadProviderStack(thread)].reverse(),
    status: topStatus === null ? "none" : (STATUS[topStatus.label] ?? topStatus.label.toLowerCase()),
    since: at(since),
    recedes: shouldRecedeThreadListRow({ status, isUnread, isWoke, isActive: open, isSelected: false }),
    unread: isUnread,
    time: at(
      section === "settled" ? resolveSettledThreadTimestamp(thread) : resolveThreadActivityTimestamp(thread),
    ),
    wakesAt: section === "snoozed" && !outline?.sharedWakeAt ? at(thread.snoozedUntil) : null,
    pinned: thread.pinnedAt != null,
    pullRequests: pullRequestsOf(thread),
    subagents: thread.runningSubagentCount ?? 0,
    open,
    canSnooze: canSnooze(thread, { now: view.now }),
    group: outline?.group.id ?? null,
    lastInGroup: outline !== undefined && (outline.collapsed || outline.members.at(-1) === thread),
  };
}

function groupRow(outline) {
  const heading = outline.collapsed ? resolveHeadingStatus(outline.members, {}) : null;
  return {
    kind: "group",
    key: outline.id,
    section: outline.section,
    name: outline.group.name,
    icon: outline.group.icon ?? null,
    members: outline.members.map(keyOf),
    partial: outline.partial,
    collapsed: outline.collapsed,
    active: outline.active,
    status:
      heading === null
        ? "none"
        : heading.status === "ready"
          ? "done"
          : heading.status === "working" && heading.goal
            ? "goal"
            : heading.status,
    pullRequests: threadGroupPullRequestCount(outline.members),
    wakesAt: at(outline.sharedWakeAt),
  };
}

export function listOf(view) {
  const { options } = view;
  const sections = sectionsOf(view);
  const outlines = outlinesOf(view, sections);
  const folders = foldersOf(view, sections);
  const rows = [];
  const drafts = options.drafts
    .filter(
      (draft) =>
        !options.hiddenServers.includes(draft.server) &&
        (view.scope.scopedProjectKeys?.has(`${draft.server}:${draft.project}`) ?? true),
    )
    .toSorted((left, right) => right.createdAt - left.createdAt);
  for (const draft of drafts) {
    rows.push({ kind: "draft", key: `draft:${draft.key}`, open: draft.key === options.openDraft });
  }
  if (drafts.length > 0) rows.push({ kind: "divider", key: "divider" });

  const push = (threads, section) => {
    for (const thread of threads) {
      const outline = outlines.get(keyOf(thread));
      if (outline?.members[0] === thread) rows.push(groupRow(outline));
      if (outline?.collapsed && keyOf(thread) !== view.open) continue;
      const slim = section === "snoozed" || section === "settled";
      const look = outline ? "member" : slim ? "slim" : "card";
      rows.push(threadRow(view, thread, section, look, outline));
    }
  };
  const inSight =
    sections.pinnedThreads.length +
    sections.activeThreads.length +
    sections.workingThreads.length +
    sections.snoozedThreads.length;
  const hasFolders = folders !== null && folders.length > 0;
  if (hasFolders || inSight + sections.settledCount > 0) {
    push(sections.pinnedThreads, "pinned");
    if (folders === null) push(sections.activeThreads, "active");
    for (const folder of folders ?? []) {
      const { projectKey, displayName, pinned } = folder.group;
      rows.push({
        kind: "folder",
        key: `folder:${projectKey}`,
        title: displayName,
        pinned,
        collapsed: folder.collapsed,
        hidden: folder.hidden.length,
        dot: folder.hidden.length > 0 ? resolveSidebarFolderDot(folder.hidden) : null,
      });
      const look = options.folders.twoLines ? "folder-two-lines" : "folder";
      for (const thread of folder.threads) rows.push(threadRow(view, thread, "active", look));
      if (folder.canShowLess || (!folder.collapsed && folder.hidden.length > 0)) {
        rows.push({
          kind: "more",
          key: `folder:${projectKey}:more`,
          count: folder.hidden.length,
          less: folder.canShowLess,
        });
      }
    }
    const shelves = [
      ["working", sections.workingThreads.length, sections.visibleWorkingThreads, options.workingOpen],
      ["snoozed", sections.snoozedThreads.length, sections.visibleSnoozedThreads, options.snoozedOpen],
      ["settled", sections.settledCount, sections.renderedSettledThreads, options.settledOpen],
    ].filter(([section, count]) => section === "settled" || count > 0);
    for (const [place, [section, count, shown, open]] of shelves.entries()) {
      rows.push({ kind: "shelf", key: `shelf:${section}`, count, open, first: place === 0 });
      push(shown, section);
      if (section === "settled" && open && sections.hiddenSettledCount > 0) {
        rows.push({
          kind: "more",
          key: "shelf:settled:more",
          count: sections.hiddenSettledCount,
          less: false,
        });
      }
    }
  }
  let jump = 0;
  for (const row of rows) {
    row.jump = (row.kind === "draft" || row.kind === "thread") && jump < 9 ? (jump += 1) : null;
  }
  const isEmpty =
    drafts.length === 0 &&
    !hasFolders &&
    inSight === 0 &&
    (sections.settledCount === 0 || view.scope.projectGroups.length > 0);
  return { rows, isEmpty };
}
