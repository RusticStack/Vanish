// Projects, their workspaces and the threads in those as rows, for invented data. Rust does this for real lists.
import { rowKey, type Activity, type Filter, type Options, type Row, type RowStatus, type ThreadRow, type WorkspaceRow } from "./data";

export interface InventedWorkspace {
  /** The project's own folder without a name. */
  name?: string;
  server: string;
  projectId: string;
  path: string;
  branch?: string | null;
  threads: readonly ThreadRow[];
  /** Workspaces that its threads started. */
  children?: readonly InventedWorkspace[];
}

export interface InventedProject {
  key: string;
  title: string;
  pinned: boolean;
  /** Null for threads without a project, which stand directly below it. */
  workspaces: readonly InventedWorkspace[] | null;
  threads?: readonly ThreadRow[];
}

type Shown = "all" | "urgent" | "open";
const urgency: readonly RowStatus[] = ["input", "approval", "action", "limited", "failed", "preparing", "working", "goal", "waiting", "woke", "done"];
const rank = (status: RowStatus) => urgency.indexOf(status) >>> 0;
const worst = (threads: readonly ThreadRow[]): RowStatus => urgency.find((status) => threads.some((thread) => thread.status === status)) ?? "none";
export function activity(threads: readonly ThreadRow[]): Activity {
  const count = (...statuses: RowStatus[]) => threads.filter(({ status }) => statuses.includes(status)).length;
  return { total: threads.length, waiting: count("approval", "input", "action"), running: count("preparing", "working", "goal"), failed: count("failed", "limited"), unread: count("done") };
}

export function filtered(threads: readonly ThreadRow[], filter: Filter): [string, Row][] {
  return threads.filter((thread) => filter === "history" || activity([thread])[filter])
    .map((thread) => [rowKey(thread), { kind: "thread", depth: 0, thread: { ...thread, look: "card" } }]);
}

export function levels(projects: readonly InventedProject[], now: Options): [string, Row][] {
  const rows: [string, Row][] = [];
  const isOpen = (thread: ThreadRow) => now.open != null && rowKey(now.open) === rowKey(thread);
  const isShown = (thread: ThreadRow, shown: Shown) => shown === "all" || isOpen(thread) || (shown === "urgent" && rank(thread.status) <= rank("failed"));

  const draft = ({ key, server, projectId, preview }: Options["drafts"][number], project: string | null, depth: number) =>
    rows.push([`draft:${key}`, { kind: "draft", depth, draft: { draft: key, server, projectId, project, preview, open: now.openDraft === key } }]);

  const lines = (place: string, threads: readonly ThreadRow[], depth: number, shown: Shown) => {
    const all = now.expanded.includes(place);
    const room = now.phone ? 2 : now.compact ? 3 : 5;
    const priority = (thread: ThreadRow) => isOpen(thread) ? -2 : thread.pinned ? -1 : rank(thread.status);
    const preview = [...threads].sort((a, b) => priority(a) - priority(b)).slice(0, room);
    const listed = threads.filter((thread) => isShown(thread, shown) && (shown !== "all" || all || preview.includes(thread)));
    for (const thread of listed) rows.push([rowKey(thread), { kind: "thread", depth, thread: { ...thread, open: isOpen(thread) } }]);
    if (shown === "all" && threads.length > room) {
      const hidden = activity(threads.filter((thread) => !listed.includes(thread)));
      rows.push([`${place}:more`, { kind: "more", depth, more: { place, count: hidden.total, total: threads.length, hidden, worktrees: false, less: all } }]);
    }
  };

  const fold = (place: string, count: number, threads: readonly ThreadRow[]) => {
    const collapseKey = `children:${place}`;
    const collapsed = now.toggledGroups.includes(collapseKey);
    const states = [...new Set(threads.map((thread) => thread.status))].sort((a, b) => rank(a) - rank(b));
    const hidden = states.map((status) => {
      const alike = threads.filter((thread) => thread.status === status);
      return { status, count: alike.length, providers: alike.slice(0, 3).flatMap((thread) => thread.providers[0] ?? []) };
    });
    rows.push([collapseKey, { kind: "fold", depth: 2, fold: { collapseKey, collapsed, count, hidden: collapsed ? hidden : [] } }]);
    return collapsed;
  };

  const workspace = (one: InventedWorkspace, project: InventedProject, depth: number, shown: Shown, compact: boolean) => {
    const { server, projectId, path, name, branch = null, children = [] } = one;
    const key = `${server}:${path}`;
    const threads = [...one.threads].sort((a, b) => Number(b.pinned) - Number(a.pinned));
    const drafts = name === undefined || depth > 0 ? now.drafts.filter((draft) => draft.server === server && draft.projectId === projectId && !draft.newWorktree && (draft.worktree ?? null) === (name === undefined ? null : path)) : [];
    if (shown === "all" || threads.some((thread) => isShown(thread, shown)) || drafts.some((draft) => draft.key === now.openDraft)) {
      const first = rows.length;
      const open = threads.some(isOpen) || drafts.some((draft) => draft.key === now.openDraft);
      const pull = threads.find((thread) => thread.pullRequest);
      const collapseKey = `agents:${key}`;
      const collapsed = shown !== "all" || now.toggledGroups.includes(collapseKey) || (compact && !open && !drafts.length && !now.openedWorkspaces.includes(key));
      const row: WorkspaceRow = {
        collapseKey, collapsed, activity: activity(threads),
        workspace: key, project: project.key, server, projectId, path, primary: name === undefined, name: name ?? project.title, branch, below: name === undefined ? branch : null,
        serverLabel: threads[0]?.serverLabel ?? "This computer", thisMachine: threads[0]?.thisMachine ?? server === "local",
        threads: threads.map(({ server, thread }) => ({ server, thread })), status: worst(threads),
        time: threads.length > 0 ? Math.max(...threads.map((thread) => thread.time ?? 0)) : null,
        pullRequest: pull?.pullRequest ?? null, pullRequests: pull?.pullRequests ?? 0,
        opens: threads[0] ? { server: threads[0].server, thread: threads[0].thread } : null, open, pinned: threads.some((thread) => thread.pinned),
      };
      rows.push([`workspace:${key}`, { kind: "workspace", depth, workspace: row }]);
      for (const one of drafts) if (!collapsed || one.key === now.openDraft) draft(one, project.key, 2);
      lines(key, threads, 2, collapsed && shown === "all" ? "open" : shown);
      if (open) {
        rows.slice(first).forEach(([, row], at, all) => {
          row.card = all.length === 1 ? "whole" : at === 0 ? "top" : at === all.length - 1 ? "bottom" : "middle";
        });
      }
    }
    const folded = shown === "all" && children.length > 0 && fold(key, children.length, children.flatMap((child) => child.threads));
    for (const child of children) workspace(child, project, 2, folded ? "urgent" : shown, compact);
  };

  for (const project of projects) {
    const collapsed = now.collapsedProjects.includes(project.key);
    const all = (list: readonly InventedWorkspace[]): ThreadRow[] => list.flatMap((one) => [...one.threads, ...all(one.children ?? [])]);
    const threads = project.workspaces ? all(project.workspaces) : (project.threads ?? []);
    const hasDraft = now.drafts.some((draft) => project.workspaces?.some(({ server, projectId }) => server === draft.server && projectId === draft.projectId));
    if (!threads.length && !project.pinned && !now.scope.includes(project.key) && !hasDraft) continue;
    const first = !rows.length;
    if (first && !now.phone) rows.push(["projects", { kind: "projects", depth: 0 }]);
    rows.push([
      `folder:${project.key}`,
      { kind: "folder", depth: 0, folder: { project: project.key, title: project.title, pinned: project.pinned, scratch: project.workspaces === null, git: project.workspaces !== null, collapsed, count: threads.length, status: collapsed ? worst(threads) : "none" } },
    ]);
    const shown = collapsed ? "open" : "all";
    if (project.workspaces === null) {
      lines(project.key, threads, 1, shown);
      continue;
    }
    const own = (one: Options["drafts"][number]) => project.workspaces!.some(({ server, projectId }) => server === one.server && projectId === one.projectId);
    for (const one of now.drafts.filter((one) => one.newWorktree && own(one))) if (!collapsed || one.key === now.openDraft) draft(one, project.key, 1);
    const place = (one: InventedWorkspace) => now.workspaceOrder.indexOf(`${one.server}:${one.path}`);
    const isPinned = (one: InventedWorkspace) => one.threads.some((thread) => thread.pinned);
    const order = [...project.workspaces].sort((a, b) => Number(isPinned(b)) - Number(isPinned(a)) || Number(b.name === undefined) - Number(a.name === undefined) || place(a) - place(b));
    const key = `worktrees:${project.key}:more`;
    const less = now.expanded.includes(key);
    const priority = (one: InventedWorkspace) => all([one]).some(isOpen) ? 0 : isPinned(one) ? 1 : one.threads.length ? 2 : 3;
    const room = now.compact && now.phone && order.length >= 3 ? 1 : now.compact && order.length > 3 ? 2 : 3;
    const preview = [...order].sort((a, b) => priority(a) - priority(b)).slice(0, room);
    const hidden = order.filter((one) => !preview.includes(one) && !less && !collapsed);
    for (const one of order) {
      if (!hidden.includes(one)) workspace(one, project, 1, shown, (projects.length > 3 || order.length > room) && !(first && !now.open && one === order[0]));
    }
    if (!collapsed && order.length > room) rows.push([key, { kind: "more", depth: 1, more: { place: key, count: order.length - room, total: order.length, less, hidden: activity(all(hidden)), worktrees: true } }]);
  }
  return rows;
}

/** The order after a workspace is dropped beside another of its project; null where that means nothing. */
export function dropWorkspace(rows: ReadonlyMap<string, Row>, before: readonly string[], dragged: string, over: string, lower: boolean): string[] | null {
  const project = rows.get(dragged)?.workspace?.project;
  const beside = [...rows.values()].flatMap(({ workspace, depth }) => (workspace && depth === 1 && workspace.project === project && !workspace.primary && !workspace.pinned ? [workspace.workspace] : []));
  const [from, to] = [dragged, over].map((row) => row.slice("workspace:".length)) as [string, string];
  if (!beside.includes(from) || !beside.includes(to)) return null;
  const order = beside.filter((other) => other !== from);
  order.splice(order.indexOf(to) + (lower ? 1 : 0), 0, from);
  return order.join() === beside.join() ? null : [...before.filter((other) => !beside.includes(other)), ...order];
}
