// Projects, their workspaces and the threads in those as rows, for invented data. Rust does this for real lists.
import { rowKey, type FoldRow, type Options, type Row, type RowStatus, type ThreadRow, type WorkspaceRow } from "./data";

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
const FOLDS_FROM = 3;
const PREVIEW = 6;

export function levels(projects: readonly InventedProject[], now: Options): [string, Row][] {
  const rows: [string, Row][] = projects.length > 0 ? [["projects", { kind: "projects", depth: 0 }]] : [];
  const isOpen = (thread: ThreadRow) => now.open != null && rowKey(now.open) === rowKey(thread);
  const isShown = (thread: ThreadRow, shown: Shown) => shown === "all" || isOpen(thread) || (shown === "urgent" && rank(thread.status) <= rank("failed"));

  const draft = ({ key, server, projectId, preview }: Options["drafts"][number], project: string | null, depth: number) =>
    rows.push([`draft:${key}`, { kind: "draft", depth, draft: { draft: key, server, projectId, project, preview, open: now.openDraft === key } }]);

  const lines = (place: string, threads: readonly ThreadRow[], depth: number, shown: Shown) => {
    const all = now.expanded.includes(place);
    const listed = threads.filter((thread, at) => isShown(thread, shown) && (shown !== "all" || all || at < PREVIEW || isOpen(thread) || thread.status !== "none"));
    for (const thread of listed) rows.push([rowKey(thread), { kind: "thread", depth, thread: { ...thread, open: isOpen(thread) } }]);
    if (shown === "all" && threads.length > PREVIEW && (all || listed.length < threads.length)) {
      rows.push([`${place}:more`, { kind: "more", depth, more: { place, count: threads.length - listed.length, less: all } }]);
    }
  };

  const fold = (kind: FoldRow["kind"], place: string, count: number, threads: readonly ThreadRow[]) => {
    const collapseKey = `${kind}:${place}`;
    const collapsed = now.toggledGroups.includes(collapseKey);
    const states = [...new Set(threads.map((thread) => thread.status))].sort((a, b) => rank(a) - rank(b));
    const hidden = states.map((status) => {
      const alike = threads.filter((thread) => thread.status === status);
      return { status, count: alike.length, providers: alike.slice(0, 3).flatMap((thread) => thread.providers[0] ?? []) };
    });
    rows.push([collapseKey, { kind: "fold", depth: 2, fold: { kind, collapseKey, collapsed, count, hidden: collapsed ? hidden : [] } }]);
    return collapsed;
  };

  const workspace = (one: InventedWorkspace, project: InventedProject, depth: number, shown: Shown) => {
    const { server, projectId, path, name, branch = null, children = [] } = one;
    const key = `${server}:${path}`;
    const threads = [...one.threads].sort((a, b) => Number(b.pinned) - Number(a.pinned));
    const drafts = name === undefined || depth > 0 ? now.drafts.filter((draft) => draft.server === server && draft.projectId === projectId && !draft.newWorktree && (draft.worktree ?? null) === (name === undefined ? null : path)) : [];
    if (shown === "all" || threads.some((thread) => isShown(thread, shown)) || drafts.some((draft) => draft.key === now.openDraft)) {
      const first = rows.length;
      const open = threads.some(isOpen) || drafts.some((draft) => draft.key === now.openDraft);
      const pull = threads.find((thread) => thread.pullRequest);
      const row: WorkspaceRow = {
        workspace: key, project: project.key, server, projectId, path, primary: name === undefined, name: name ?? project.title, branch, below: name === undefined ? branch : null,
        serverLabel: threads[0]?.serverLabel ?? "This computer", thisMachine: threads[0]?.thisMachine ?? server === "local",
        threads: threads.map(({ server, thread }) => ({ server, thread })), status: worst(threads),
        time: threads.length > 0 ? Math.max(...threads.map((thread) => thread.time ?? 0)) : null,
        pullRequest: pull?.pullRequest ?? null, pullRequests: pull?.pullRequests ?? 0,
        opens: threads[0] ? { server: threads[0].server, thread: threads[0].thread } : null, open, pinned: threads.some((thread) => thread.pinned),
      };
      rows.push([`workspace:${key}`, { kind: "workspace", depth, workspace: row }]);
      const folded = shown === "all" && threads.length >= FOLDS_FROM && fold("agents", key, threads.length, threads);
      for (const one of drafts) if (shown === "all" || one.key === now.openDraft) draft(one, project.key, 2);
      lines(key, threads, 2, folded ? "urgent" : shown);
      if (open) {
        rows.slice(first).forEach(([, row], at, all) => {
          row.card = all.length === 1 ? "whole" : at === 0 ? "top" : at === all.length - 1 ? "bottom" : "middle";
        });
      }
    }
    const folded = shown === "all" && children.length > 0 && fold("children", key, children.length, children.flatMap((child) => child.threads));
    for (const child of children) workspace(child, project, 2, folded ? "urgent" : shown);
  };

  for (const project of projects) {
    const collapsed = now.collapsedProjects.includes(project.key);
    const all = (list: readonly InventedWorkspace[]): ThreadRow[] => list.flatMap((one) => [...one.threads, ...all(one.children ?? [])]);
    const threads = project.workspaces ? all(project.workspaces) : (project.threads ?? []);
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
    for (const one of order) workspace(one, project, 1, shown);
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
