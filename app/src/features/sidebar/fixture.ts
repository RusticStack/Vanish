// The sidebar over the invented threads, for tests and pictures. Real lists come from Rust.
import { signal } from "nsh";
import type { FixtureClient } from "../../fixtures";
import { client, type ChatRef, type Thread } from "../../shell/api";
import { rowKey, type Action, type Options, type PullRequestLink, type Row, type RowStatus, type Section, type SidebarData, type ThreadRow, type Verb } from "./data";
import { activity, dropWorkspace, filtered, levels, type InventedProject, type InventedWorkspace } from "./fixture-levels";

const inverse: Partial<Record<Verb, Verb>> = { settle: "unsettle", snooze: "wake", unpin: "pin", archive: "unarchive" };

/** As the server knows it: a wake time nobody reaches. */
const UNTIL_PULL_REQUEST = Date.UTC(9999, 11, 31, 23, 59, 59, 1);

function threads(): Thread[] {
  const list = client().threads;
  return list.keys().flatMap((key) => list.row(key) ?? []);
}

/** The worktree of a thread that has a branch of its own. */
const folder = ({ branch }: Thread) => (branch && branch !== "main" ? `C:/work/worktrees/${branch.replaceAll("/", "-")}` : null);

const statusOf = (thread: Thread): RowStatus =>
  thread.attention === "approval" ? "approval"
  : thread.attention === "question" ? "input"
  : thread.status === "running" ? "working"
  : thread.status === "failed" ? "failed"
  : thread.unread ? "done" : "none";

const linkOf = ({ pullRequest }: Thread): PullRequestLink | null => (pullRequest ? { ...pullRequest, checks: pullRequest.checks ?? null } : null);

const destination = (row?: Row) => row?.thread
  ? { chat: { server: row.thread.server, thread: row.thread.thread } }
  : row?.draft ? { draft: row.draft.draft } : null;

/** Whether `above`, a heading somewhere above `row`, is one that lists it. */
function lists(above: Row, row: Row): boolean {
  if (above.folder || above.shelf) return true;
  if (row.workspace) return row.depth === 2 && !!above.fold;
  if (row.fold) return above.workspace != null && above.depth === 1;
  if (above.group) return row.thread?.group === above.group.group;
  return above.workspace != null || above.fold != null;
}

export function fixtureSidebar(): SidebarData {
  const options = signal<Options | null>(null);
  const snoozed = signal<ReadonlyMap<string, number>>(new Map());
  const archived = signal<ReadonlySet<string>>(new Set());
  const excepted = signal<ReadonlySet<string>>(new Set<string>());
  const pinned = signal<ReadonlySet<string>>(new Set());
  const keyOf = (thread: Thread) => rowKey({ server: thread.server, thread: thread.id });
  const projectKey = (thread: Thread) => (thread.projectId == null ? null : `${thread.server}/${thread.projectId}`);
  const sectionOf = (thread: Thread): Section =>
    snoozed().has(keyOf(thread)) ? "snoozed" : thread.settled ? "settled" : thread.pinned ? "pinned" : "active";
  const look = (section: Section): ThreadRow["look"] =>
    section === "snoozed" || section === "settled" ? "slim" : options()?.byProject ? "folder" : "card";
  const title = (thread: Thread) => client().projects().find((item) => item.server === thread.server && item.id === thread.projectId)?.title ?? null;
  const present = () => threads().filter((thread) => !archived().has(keyOf(thread)));
  const rowOf = (thread: Thread): ThreadRow => {
    const section = sectionOf(thread);
    const open = options()?.open ?? null;
    return {
      server: thread.server,
      thread: thread.id,
      branch: thread.branch,
      finished: statusOf(thread) === "none" && thread.status === "done",
      look: look(section),
      section,
      title: thread.title,
      retitling: false,
      project: projectKey(thread),
      projectTitle: title(thread),
      serverLabel: client().connections().find((item) => item.server === thread.server)?.label ?? thread.server,
      thisMachine: true,
      inWorktree: thread.branch != null && thread.branch !== "main",
      providers: thread.provider ? [thread.provider] : [],
      status: section === "snoozed" || section === "settled" ? "none" : statusOf(thread),
      statusSince: thread.status === "running" ? thread.updatedAt : null,
      recedes: statusOf(thread) === "none" || statusOf(thread) === "working",
      time: thread.updatedAt,
      wakesAt: snoozed().get(keyOf(thread)) ?? null,
      waitsForPullRequest: snoozed().get(keyOf(thread)) === UNTIL_PULL_REQUEST,
      note: thread.attention === "approval" ? "npm test -- routes/public --coverage" : thread.attention === "question" ? "Does it also flicker with animations off?" : null,
      pinned: thread.pinned,
      pullRequest: linkOf(thread),
      pullRequests: thread.pullRequest ? 1 : 0,
      subagents: 0,
      open: open !== null && rowKey(open) === keyOf(thread),
      canSnooze: section !== "settled",
      group: null,
      lastInGroup: false,
      started: false,
    };
  };
  /** The projects in the order the options ask for; without one, as the client has them. */
  const ordered = (now: Options | null) => {
    const place = (key: string) => now?.manualOrder.indexOf(key) ?? -1;
    const list = projects();
    return now?.projectOrder === "manual" ? list.sort((a, b) => (place(a.key) >>> 0) - (place(b.key) >>> 0)) : list;
  };
  /** The project's own folder, then a workspace for every worktree. */
  const workspaces = (project: ReturnType<typeof projects>[number], threads: Thread[]): InventedWorkspace[] => {
    const at = project.members[0]!;
    const place = { server: at.server, projectId: at.id };
    const trees = [...new Set(threads.flatMap((thread) => folder(thread) ?? []))];
    return [
      { ...place, path: at.path, branch: "main", threads: threads.filter((thread) => folder(thread) === null).map(rowOf) },
      ...trees.map((path) => {
        const own = threads.filter((thread) => folder(thread) === path);
        return { ...place, path, name: own[0]!.branch!, branch: own[0]!.branch, threads: own.map(rowOf) };
      }),
    ];
  };
  const folders = (threads: Thread[], now: Options): InventedProject[] => {
    const list = ordered(now).filter((project) => now.scope.length === 0 || now.scope.includes(project.key));
    const loose = threads.filter((thread) => projectKey(thread) === null).map(rowOf);
    return [
      ...[...list.filter((project) => project.pinned), ...list.filter((project) => !project.pinned)].map((project) => ({
        key: project.key,
        title: project.title,
        pinned: project.pinned,
        workspaces: workspaces(project, threads.filter((thread) => projectKey(thread) === project.key)),
      })),
      ...(loose.length > 0 ? [{ key: "no-project", title: "No project", pinned: false, workspaces: null, threads: loose }] : []),
    ];
  };
  const cached = {
    options: undefined as Options | null | undefined,
    snoozed: undefined as ReadonlyMap<string, number> | undefined,
    archived: undefined as ReadonlySet<string> | undefined,
    projects: undefined as readonly ReturnType<ReturnType<typeof client>["projects"]>[number][] | undefined,
    connections: undefined as readonly ReturnType<ReturnType<typeof client>["connections"]>[number][] | undefined,
    threadKeys: [] as readonly string[],
    threadRows: [] as readonly Thread[],
    rows: new Map<string, Row>(),
    keys: [] as string[],
    activity: activity([]),
  };
  const sameList = <T>(a: readonly T[], b: readonly T[]) => a.length === b.length && a.every((item, i) => item === b[i]);
  const rows = () => {
    const now = options();
    const snoozedNow = snoozed();
    const archivedNow = archived();
    const projectsNow = client().projects();
    const connectionsNow = client().connections();
    const list = client().threads;
    const threadKeys = list.keys();
    const threadRows = threadKeys.flatMap((key) => list.row(key) ?? []);
    if (
      cached.options === now &&
      cached.snoozed === snoozedNow &&
      cached.archived === archivedNow &&
      cached.projects === projectsNow &&
      cached.connections === connectionsNow &&
      sameList(cached.threadKeys, threadKeys) &&
      sameList(cached.threadRows, threadRows)
    ) {
      return cached.rows;
    }
    const made = new Map<string, Row>();
    const shown = threadRows
      .filter((thread) => !archivedNow.has(keyOf(thread)))
      .filter((thread) => !now?.hiddenServers.includes(thread.server))
      .filter((thread) => !now || now.scope.length === 0 || now.scope.includes(projectKey(thread) ?? ""))
      .sort((a, b) => b.updatedAt - a.updatedAt);
    const of = (section: Section) => shown.filter((thread) => sectionOf(thread) === section);
    let jump = 0;
    const put = (key: string, row: Row) => made.set(key, row.thread || row.draft ? { ...row, jump: ++jump <= 9 ? jump : null } : row);
    const add = (thread: Thread) => put(keyOf(thread), { kind: "thread", depth: 0, thread: rowOf(thread) });
    cached.activity = activity(shown.map(rowOf));
    if (now?.filter) {
      for (const [key, row] of filtered(shown.map(rowOf), now.filter)) put(key, row);
    } else if (now?.byProject) {
      for (const [key, row] of levels(folders([...of("pinned"), ...of("active")], now), now)) put(key, row);
    } else {
      for (const { key, server, projectId, preview } of [...(now?.drafts ?? [])].sort((a, b) => b.createdAt - a.createdAt)) {
        put(`draft:${key}`, { kind: "draft", depth: 0, draft: { draft: key, server, projectId, project: projectId && `${server}/${projectId}`, preview, open: now?.openDraft === key } });
      }
      if (made.size > 0) made.set("drafts", { kind: "divider", depth: 0 });
      of("pinned").forEach(add);
      of("active").forEach(add);
    }
    for (const section of ["snoozed", "settled"] as const) {
      if (now?.filter) break;
      const threads = of(section);
      const open = section === "snoozed" ? now?.snoozedOpen : now?.settledOpen;
      if (threads.length === 0) continue;
      made.set(`shelf:${section}`, { kind: "shelf", depth: 0, shelf: { section, count: threads.length, open: open ?? true, first: ![...made.values()].some((row) => row.kind === "shelf") } });
      if (open ?? true) threads.forEach(add);
    }
    cached.options = now;
    cached.snoozed = snoozedNow;
    cached.archived = archivedNow;
    cached.projects = projectsNow;
    cached.connections = connectionsNow;
    cached.threadKeys = threadKeys;
    cached.threadRows = threadRows;
    cached.rows = made;
    cached.keys = [...made.keys()];
    return made;
  };
  const keys = () => {
    rows();
    return cached.keys;
  };
  const find = (chat: ChatRef) => threads().find((thread) => keyOf(thread) === rowKey(chat));
  const projects = () =>
    client().projects().map((project) => ({
      key: `${project.server}/${project.id}`,
      chatCount: present().filter((thread) => thread.server === project.server && thread.projectId === project.id).length,
      title: project.title,
      members: [{ server: project.server, id: project.id, path: project.path }],
      pinned: pinned().has(project.id),
      icon: null,
      pictureOpen: false,
    }));
  const has = (text: string, query: string) => text.toLowerCase().includes(query.trim().toLowerCase());
  const hit = (thread: Thread) => ({ server: thread.server, thread: thread.id, title: thread.title, project: projectKey(thread), projectTitle: title(thread), provider: thread.provider, serverLabel: rowOf(thread).serverLabel, branch: thread.branch, settled: thread.settled, time: thread.updatedAt, pullRequest: null, excerpt: [] });
  const steps = new Map<number, Verb>();
  const each = async (chats: readonly ChatRef[], change: (chat: ChatRef) => Promise<void>) => void (await Promise.all(chats.map(change)));
  const change = (chat: ChatRef, patch: Partial<Thread>) => (client() as FixtureClient).change(chat, patch);
  const run = async (chats: ChatRef[], action: Action, step = 0) => {
    const verb = inverse[action.verb];
    if (verb) steps.set(step, verb);
    const wake = () => snoozed.update((map) => new Map([...map].filter(([key]) => !chats.some((chat) => rowKey(chat) === key))));
    if (action.verb === "pin" || action.verb === "unpin") await each(chats, (chat) => change(chat, { pinned: action.verb === "pin" }));
    else if (action.verb === "settle" || action.verb === "unsettle") await each(chats, (chat) => change(chat, { settled: action.verb === "settle" }));
    else if (action.verb === "rename") await each(chats, (chat) => client().renameThread(chat, action.title ?? ""));
    else if (action.verb === "delete") await each(chats, (chat) => client().deleteThread(chat));
    else if (action.verb === "snooze") snoozed.update((map) => new Map([...map, ...chats.map((chat) => [rowKey(chat), action.until ?? 0] as const)]));
    else if (action.verb === "wake") wake();
    else if (action.verb === "neverSettle") excepted.update((set) => new Set([...set, ...chats.map(rowKey)]));
    else if (action.verb === "autoSettle") excepted.update((set) => new Set([...set].filter((key) => !chats.some((chat) => rowKey(chat) === key))));
    else if (action.verb === "archive") archived.update((set) => new Set([...set, ...chats.map(rowKey)]));
    else if (action.verb === "unarchive") archived.update((set) => new Set([...set].filter((key) => !chats.some((chat) => rowKey(chat) === key))));
  };
  return {
    jump(number) {
      return destination(this.keys().map((key) => this.row(key)).find((row) => row.jump === number));
    },
    step(previous) {
      const shown = this.keys().map((key) => this.row(key)).filter((row) => row.thread || row.draft);
      if (!shown.length) return null;
      const at = shown.findIndex((row) => row.thread?.open || row.draft?.open);
      return destination(shown[previous ? (at <= 0 ? shown.length - 1 : at - 1) : (at + 1) % shown.length]);
    },
    focus(key, direction) {
      const shown = this.keys().filter((key) => !["divider", "projects"].includes(this.row(key).kind));
      if (direction === "home") return shown[0] ?? null;
      if (direction === "end") return shown.at(-1) ?? null;
      const at = shown.indexOf(key);
      if (at < 0) return null;
      if (direction !== "parent") return shown[at + (direction === "down" ? 1 : -1)] ?? key;
      const row = this.row(key);
      if (row.folder || row.shelf) return null;
      for (let i = at - 1; i >= 0; i--) {
        const above = shown[i]!;
        if (lists(this.row(above), row)) return above;
      }
      return null;
    },
    threadRange(from, to) {
      const threads = this.keys().filter((key) => this.row(key).thread);
      const a = threads.indexOf(from);
      const b = threads.indexOf(to);
      return b < 0 ? [] : a < 0 ? [to] : threads.slice(Math.min(a, b), Math.max(a, b) + 1);
    },
    keys,
    row: (key) => rows().get(key) ?? { kind: "divider", depth: 0 },
    summary: () => ({
      empty: rows().size > 0 ? null : client().projects().length === 0 ? "noProjects" : (options()?.scope.length ?? 0) > 0 ? "noneInScope" : "noThreads",
      activity: cached.activity,
    }),
    projects,
    project: (key) => projects().find((project) => project.key === key),
    setOptions: options.set,
    releaseSession: async () => {},
    menu: (chats) => {
      const threads = chats.flatMap((chat) => find(chat) ?? []);
      if (!threads[0]) return null;
      const count = (test: (thread: Thread) => boolean) => threads.filter(test).length;
      return {
        count: threads.length,
        pinned: count((thread) => thread.pinned),
        settled: count((thread) => thread.settled),
        snoozed: count((thread) => snoozed().has(keyOf(thread))),
        running: count((thread) => thread.status === "running"),
        canSnooze: count((thread) => thread.settled) === 0,
        untilPullRequest: count((thread) => thread.pullRequest?.state !== "open") === 0 ? UNTIL_PULL_REQUEST : null,
        canMarkUnread: count((thread) => thread.status === "done" && !thread.unread),
        retitling: 0,
        grouped: 0,
        watching: count((thread) => thread.pullRequest?.state === "open"),
        groups: [],
        title: threads[0].title,
        branch: threads[0].branch,
        path: null,
        worktree: folder(threads[0]),
        canMove: true,
        canMoveAway: threads.length === 1 && threads[0].status !== "running",
        moveAfterRun: threads.length === 1 && threads[0].status === "running" ? "run-one" : null,
        canBecomeProject: false,
        autoSettles: !excepted().has(keyOf(threads[0])),
      };
    },
    details: (chat) => {
      const thread = find(chat);
      return thread
        ? {
            title: thread.title,
            project: projectKey(thread),
            projectTitle: title(thread),
            server: "This computer",
            thisMachine: true,
            branch: thread.branch ?? null,
            worktree: folder(thread),
            provider: thread.provider ?? null,
            model: null,
            account: null,
            earlier: [],
            problem: thread.status === "failed" ? "error" : null,
            pullRequests: linkOf(thread) ? [linkOf(thread)!] : [],
          }
        : null;
    },
    lookForPicture() {},
    pictureFailed() {},
    snoozePresets: () => [
      { id: "hour", label: "In 1 hour", when: "", until: Date.now() + 3_600_000 },
      { id: "tomorrow", label: "Tomorrow", when: "9:00 AM", until: Date.now() + 20 * 3_600_000 },
    ],
    run,
    next: (parked) => {
      const gone = new Set(parked.map(rowKey));
      const list = keys().filter((key) => ["pinned", "active"].includes(rows().get(key)?.thread?.section ?? ""));
      const at = list.findIndex((key) => gone.has(key));
      const to = [...list.slice(at + 1), ...list.slice(0, Math.max(at, 0)).reverse()].find((key) => !gone.has(key));
      const thread = to ? rows().get(to)?.thread : null;
      return thread ? { server: thread.server, thread: thread.thread } : null;
    },
    dropTarget: () => null,
    drop: async () => {},
    dropProject: (dragged, over, lower) => {
      const key = (row: string) => row.slice("folder:".length);
      const list = ordered(options()).map((project) => project.key);
      if (!list.includes(key(dragged)) || !list.includes(key(over))) return null;
      const rest = list.filter((other) => other !== key(dragged));
      rest.splice(rest.indexOf(key(over)) + (lower ? 1 : 0), 0, key(dragged));
      return rest.join() === list.join() ? null : rest;
    },
    dropWorkspace: (dragged, over, lower) => dropWorkspace(rows(), options()?.workspaceOrder ?? [], dragged, over, lower),
    canSnoozeGroup: () => false,
    runGroup: async () => {},
    editGroup: async () => {},
    iconProblem: () => null,
    undo: async (step, chats) => {
      const verb = steps.get(step);
      if (verb) await run(chats, { verb });
    },
    lookUp: () => {},
    messages: () => "idle",
    search: (query) => present().filter((thread) => has(thread.title, query)).map(hit),
    recent: (count) => [...present()].sort((a, b) => b.updatedAt - a.updatedAt).slice(0, count).map(hit),
    latest: (project) => {
      const thread = [...present()].filter((item) => projectKey(item) === project).sort((a, b) => b.updatedAt - a.updatedAt)[0];
      return thread ? { server: thread.server, thread: thread.id } : null;
    },
    searchProjects: (query) => projects().filter((project) => has(project.title, query)).map((project) => project.key),
    rank: (query, names) => names.flatMap((item, at) => ([item.name, ...item.words].some((text) => has(text, query)) ? [at] : [])),
    moveToProject: async () => {},
    places: (_chat, next) => {
      next({
        checking: true,
        places: [{ environmentId: "laptop", label: "Laptop", problem: "Checking…", addTo: null, accounts: [], projects: [] }],
      });
      let open = true;
      void Promise.resolve().then(() => open && next({
        checking: false,
        preview: {
          estimate: "21 KB",
          included: "2 untracked files included",
          paths: "src/decoder.rs\nnotes for review.txt",
          omissions: "Ignored files stay here. Large files may need a separate download.",
          revision: "sample",
        },
        places: [
          {
            environmentId: "laptop", label: "Laptop", problem: null, addTo: null,
            projects: [{ id: "harbor", title: "Harbor", path: "D:/harbor" }],
            accounts: [
              { projectId: "harbor", instanceId: "work", label: "Dev", model: "example", suggested: false, problem: null, selection: "harbor-work" },
              { projectId: "harbor", instanceId: "personal", label: "Dev", model: "example", suggested: false, problem: null, selection: "harbor-personal" },
            ],
          },
          { environmentId: "tower", label: "Tower", problem: "No project there has this repository (example/harbor-api). Add it there first.", projects: [], accounts: [], addTo: "tower" },
        ],
      }));
      return () => { open = false; };
    },
    moveAway: async () => {},
    becomeProject: async () => {},
    setProjectPinned: async (key, on) => {
      const id = key.slice(key.indexOf("/") + 1);
      pinned.update((set) => new Set(on ? [...set, id] : [...set].filter((other) => other !== id)));
    },
  };
}
