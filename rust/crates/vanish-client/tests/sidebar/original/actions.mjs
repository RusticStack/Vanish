// What the closures of Sidebar.tsx do with the list: drags, menus, the way on after a thread is put
// away, and the search. They cannot be called, so their steps stand here around the original's
// functions.
import {
  planSidebarGroupMove,
  planSidebarThreadDrop,
  resolveSidebarDropTarget,
  resolveSidebarReorderableThreadKeys,
} from "~/components/Sidebar.logic.ts";
import { deriveSidebarReorderKeys } from "~/components/Sidebar.tsx";
import { canMarkLatestRunUnread } from "~/components/threadActionMenu.logic.ts";
import { threadRuntimeCanArchive } from "runtime/state/models.ts";
import { threadCanChangeProject } from "runtime/state/peerLinks.ts";
import { canLeadThreadList, searchThreadList } from "runtime/state/threadList.ts";
import {
  filterSearchableThreads,
  leadFor,
  nextShownOrder,
  threadSearchMatchKey,
  threadSearchSubject,
} from "runtime/state/threadSearch.ts";
import { canSnooze, effectiveSnoozed, threadWokeAt } from "runtime/state/threadSettled.ts";
import { planThreadUndo } from "runtime/state/threadUndo.ts";
import { foldSearchQuery, rankMessageMatches } from "@t3tools/shared/paletteSearch";
import { keyOf } from "./view.mjs";

/** `sidebarListItems` */
export function dragItems(view, sections, outlines) {
  const rowsOf = (threads, section) =>
    threads.flatMap((thread) => {
      const key = keyOf(thread);
      const outline = outlines.get(key);
      if (!outline) return [{ kind: "thread", key, section }];
      const group = outline.group.id;
      const row = { kind: "thread", key, section, group };
      if (outline.collapsed && key !== view.open) row.hidden = true;
      if (outline.members[0] !== thread) return [row];
      const heading = { kind: "group", key: outline.id, section, group };
      if (outline.collapsed) heading.collapsed = true;
      return [heading, row];
    });
  const marker = (name) => ({ kind: "marker", marker: name });
  const shelf = (section, count, threads) =>
    count > 0 ? [marker(`${section}-header`), ...rowsOf(threads, section)] : [];
  return [
    marker("pinned-header"),
    ...rowsOf(sections.pinnedThreads, "pinned"),
    marker("pinned-divider"),
    marker("active-placeholder"),
    ...rowsOf(sections.activeThreads, "active"),
    ...shelf("working", sections.workingThreads.length, sections.visibleWorkingThreads),
    ...shelf("snoozed", sections.snoozedThreads.length, sections.visibleSnoozedThreads),
    marker("settled-header"),
    marker("settled-placeholder"),
    ...rowsOf(sections.renderedSettledThreads, "settled"),
  ];
}

/** The rows of our list that stand for a marker. */
const LABELS = {
  "pinned-header": "label:pinned",
  "pinned-divider": "label:active",
  "working-header": "shelf:working",
  "snoozed-header": "shelf:snoozed",
  "settled-header": "shelf:settled",
};

/** A drag of one item over another as the native screen names it; null for what it does not draw. */
export function dragOver(items, from, to) {
  const [dragged, over] = [items[from], items[to]];
  if (dragged.kind === "marker" || dragged.hidden || over.hidden) return null;
  const row = over.kind === "marker" ? LABELS[over.marker] : over.key;
  if (row === undefined) return null;
  // A closed heading takes a thread also from below, where an open one ends what lies above it.
  const isTaken = over.kind === "group" && over.collapsed === true && dragged.kind === "thread";
  return {
    dragged: dragged.key,
    over: row,
    lower: to > from || isTaken,
    overId: over.kind === "marker" ? `marker:${over.marker}` : over.key,
  };
}

/** What each step of an undo sends (`runUndoPlan` in useThreadActions.ts). */
const UNDO = {
  unsettle: (step) => ["unsettle", timeOf(step.restoreUnsettledAt)],
  pin: (step) => ["pin", step.orderKey],
  reorderActive: (step) => ["reorder-active", step.orderKey],
  snooze: (step) => ["snooze", timeOf(step.snoozedUntil)],
};
const timeOf = (date) => (date == null ? null : Date.parse(date));

export function makeDrops(view, sections, outlines, items) {
  const threadByKey = new Map(view.threads.map((thread) => [keyOf(thread), thread]));
  const groupOutlines = new Map([...outlines.values()].map((outline) => [outline.id, outline]));
  const outlineOfGroup = new Map([...outlines.values()].map((outline) => [outline.group.id, outline]));
  const everyServer = new Set(view.servers.map((server) => server.key));
  const connected = view.servers.filter((server) => server.phase === "connected").map(({ key }) => key);
  const { pinnedKeysById, activeKeysById, reorderableKeys } = deriveSidebarReorderKeys({
    enabled: true,
    threads: view.threads,
    activeThreads: sections.activeThreads,
    visibleThreads: sections.visibleThreads,
    workingShelfEnabled: sections.workingShelfEnabled,
    inboxReturnAt: sections.inboxReturnAt,
    draggableThreadKeys: resolveSidebarReorderableThreadKeys({
      threads: sections.visibleThreads,
      serverConfigs: everyServer,
      connectedEnvironmentIds: connected,
    }),
    threadByKey,
    operableEnvironments: new Set(connected),
  });
  const pinnedKeys = sections.pinnedThreads.map(keyOf);
  const activeKeys = sections.activeThreads.map(keyOf);
  const sectionOf = new Map(items.flatMap((item) => (item.kind === "thread" ? [[item.key, item.section]] : [])));

  const planDrop = (activeKey, overId) => {
    const target = resolveSidebarDropTarget(items, activeKey, overId);
    if (target === null) return null;
    const isPinned = target.section === "pinned";
    const order = isPinned ? target.pinnedOrder : target.activeOrder;
    const current = isPinned ? pinnedKeys : activeKeys;
    const keepsOrder = order.length === current.length && order.every((key, at) => key === current[at]);
    const outline = groupOutlines.get(activeKey);
    if (outline) {
      if (order.every((key, at) => key === current[at])) return null;
      const members = outline.members.filter((member) => !isPinned || member.pinnedAt != null);
      const assignments = planSidebarGroupMove({
        members: members.map(keyOf),
        target,
        keysById: isPinned ? pinnedKeysById : activeKeysById,
        reorderableKeys,
      });
      if (!assignments || members.length === 0) return null;
      const plan = isPinned ? { kind: "reorder-pinned", assignments } : { kind: "move-active", assignments };
      return { target, key: keyOf(members[0]), plan };
    }
    const thread = threadByKey.get(activeKey);
    const listed = sectionOf.get(activeKey);
    const source = listed === "pinned" && thread.pinnedAt == null ? "active" : listed;
    const plan = planSidebarThreadDrop({
      activeKey,
      activeSection: source,
      activePinned: thread.pinnedAt != null,
      activeSettled: thread.settledOverride === "settled",
      supportsSettlement: true,
      target,
      pinnedOrder: pinnedKeys,
      pinnedKeysById,
      reorderableKeys,
      activeOrder: activeKeys,
      activeKeysById,
    });
    if ((listed === "pinned" || target.group !== null) && plan.kind === "pin" && plan.orderKey === undefined) {
      return null;
    }
    const from = thread.group?.id ?? null;
    const to = target.group === null ? null : outlineOfGroup.get(target.group)?.group;
    const server = view.servers.find(({ key }) => key === thread.environmentId);
    const group =
      to === undefined ||
      target.group === from ||
      (listed !== "pinned" && listed !== "active") ||
      !reorderableKeys.has(activeKey) ||
      !server.threadGroupsEnabled
        ? undefined
        : { to };
    if (
      plan.kind === "none" &&
      (group === undefined || target.section !== source || target.heir !== undefined || !keepsOrder)
    ) {
      return null;
    }
    return { target, key: activeKey, plan, group };
  };

  return ({ dragged, overId }) => {
    const planned = planDrop(dragged, overId);
    if (planned === null) return null;
    const { target, key, plan, group } = planned;
    const commands = [];
    const send = (chat, name, value = null) => commands.push([chat, name, value]);
    const thread = threadByKey.get(key);
    const at = { now: view.now };
    let undo = [];
    if (plan.kind === "settle") {
      // `settleThread`; a visit that is not newer than the last one changes nothing.
      send(key, "settle");
      const wokeAt = timeOf(threadWokeAt(thread, at));
      if (wokeAt !== null && !(timeOf(thread.lastVisitedAt) >= wokeAt)) send(key, "visit", wokeAt);
      undo = planThreadUndo("settle", thread, at);
    }
    if (plan.unpin) undo = planThreadUndo("unpin", thread, at);
    if (plan.kind === "move-active") {
      if (plan.unpin) send(key, "unpin");
      if (plan.unsettle) send(key, "unsettle");
      if (plan.unsnooze) send(key, "wake");
    }
    if (plan.kind === "pin") send(key, "pin", plan.orderKey ?? null);
    const writes = plan.kind === "pin" ? plan.extraAssignments : (plan.assignments ?? []);
    for (const { id, orderKey } of writes) {
      if (plan.kind === "move-active") send(id, "reorder-active", orderKey);
      else send(id, threadByKey.get(id).pinnedAt == null ? "pin" : "reorder-pinned", orderKey);
    }
    if (group && plan.kind !== "settle") send(key, "group", group.to);
    return {
      section: target.section,
      group: target.group,
      commands,
      undo: undo.map((step) => [key, ...UNDO[step.action](step)]),
    };
  };
}

/** `planForwardNavigation` */
export function nextAfter(view, rows, parked) {
  const threads = rows.filter((row) => row.kind === "thread");
  const at = threads.findIndex((row) => row.key === view.open);
  if (at === -1) return null;
  const isAway = (row) => row.section === "settled" || row.section === "snoozed";
  const next = [...threads.slice(at + 1), ...threads.slice(0, at)].find(
    (row) => !isAway(row) && !parked.includes(row.key),
  );
  return next?.key ?? null;
}

/** The counts behind `handleMultiSelectContextMenu` and the menu of one thread. */
export function menuOf(view, keys) {
  const threads = keys.map((key) => view.threads.find((thread) => keyOf(thread) === key));
  const count = (is) => threads.filter(is).length;
  const hasGroups = threads.every(
    (thread) => view.servers.find(({ key }) => key === thread.environmentId).threadGroupsEnabled,
  );
  const canArchive = (thread) => threadRuntimeCanArchive(thread.runtime);
  return {
    pinned: count((thread) => thread.pinnedAt != null),
    settled: count((thread) => thread.settledOverride === "settled"),
    snoozed: count((thread) => effectiveSnoozed(thread, { now: view.now })),
    canSnooze: threads.every((thread) => canSnooze(thread, { now: view.now })),
    running: count((thread) => !canArchive(thread)),
    canMarkUnread: count(
      (thread) => canMarkLatestRunUnread(thread.latestRun, thread.source) && canArchive(thread),
    ),
    retitling: count((thread) => thread.titleRegeneration != null),
    grouped: count((thread) => Boolean(thread.group)),
    groups: hasGroups
      ? view.listedGroups
          .filter((group) => threads.some((thread) => thread.group?.id !== group.id))
          .map((group) => ({ id: group.id, name: group.name, icon: group.icon ?? null }))
      : null,
    canMove: threads.length === 1 ? threadCanChangeProject(threads[0]) : null,
  };
}

export function searchIn(view, sections, typed, messages) {
  const candidates = filterSearchableThreads(sections.searchableThreads);
  const projectTitleOf = (thread) => {
    const project = view.projectOf.get(`${thread.environmentId}:${thread.projectId}`);
    return project && !project.isScratch ? project.title : null;
  };
  const environmentLabelOf =
    view.servers.length > 1
      ? (thread) => view.servers.find(({ key }) => key === thread.environmentId).label
      : undefined;
  const byKey = new Map(
    candidates.map((thread) => [
      threadSearchMatchKey({ environmentId: thread.environmentId, threadId: thread.id }),
      thread,
    ]),
  );
  const subjectOf = (key) => {
    const thread = byKey.get(key);
    return thread && threadSearchSubject(thread, projectTitleOf(thread), environmentLabelOf?.(thread));
  };
  const now = view.options.now;
  const ranked = rankMessageMatches(
    messages.found.map(([environmentId, match]) => ({ ...match, environmentId })),
    (match) => subjectOf(threadSearchMatchKey(match)),
    foldSearchQuery(typed),
    now,
    { picks: false },
  );
  const matchByKey = new Map(ranked.map((match) => [threadSearchMatchKey(match), match]));
  const order = nextShownOrder(null, messages.query, [...matchByKey.keys()], Number.POSITIVE_INFINITY, {
    locked: false,
    canLead: (key) =>
      canLeadThreadList({
        match: matchByKey.get(key),
        subject: subjectOf(key),
        openThreadKey: view.open,
        query: messages.query,
        now,
      }),
  });
  const lead = leadFor(order, typed);
  const { results, contentMatches } = searchThreadList(
    candidates,
    typed,
    new Map(order.keys.map((key) => [key, { leads: key === lead }])),
    now,
    { projectTitleOf, ...(environmentLabelOf && { environmentLabelOf }), titleLimit: 50 },
  );
  const settled = new Set(sections.settledThreads);
  return results.map((thread) => ({
    key: keyOf(thread),
    settled: settled.has(thread),
    forMessages: contentMatches.includes(thread),
  }));
}
