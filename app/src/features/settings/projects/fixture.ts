// Invented projects, folders and actions. They answer like the real modules.
import type { ActionDraft, ActionList, ActionRow, LayoutCommand, ProjectActionsModule, ProjectInfo, ProjectDetailsModule, ProjectFolder } from "vanish-native";
import { client } from "../../../shell/api";

const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

export interface ProjectsScenario {
  details?: Partial<ProjectInfo>;
  layout?: LayoutCommand[];
  /** What the server says to every change. */
  fails?: string;
  fileProblem?: string;
  /** The same repository is a project on a second server too. */
  twin?: true;
  /** More pictures than fit. */
  pictures?: number;
}

const action = (id: string, name: string, command: string, more: Partial<ActionRow> = {}): ActionRow => ({ id, name, command, icon: "play", keys: "", onWorktree: false, waits: false, onSettle: false, stopOnSettle: false, preview: "", openPreview: false, ...more });

function kept<T>(first: (server: string, project: string | null) => T) {
  const values = new Map<string, T>();
  const listeners = new Set<{ key: string; listener: (value: T) => void }>();
  const keyOf = (server: string, project: string | null) => `${server}/${project ?? ""}`;
  const now = (server: string, project: string | null): T => {
    const key = keyOf(server, project);
    if (!values.has(key)) values.set(key, first(server, project));
    return values.get(key)!;
  };
  return {
    now,
    put(server: string, project: string | null, value: T) {
      const key = keyOf(server, project);
      values.set(key, value);
      for (const entry of listeners) if (entry.key === key) entry.listener(value);
    },
    onChange(server: string, project: string | null, listener: (value: T) => void) {
      const entry = { key: keyOf(server, project), listener };
      listeners.add(entry);
      return () => {
        listeners.delete(entry);
      };
    },
  };
}

export function fixtureProjects(scenario: ProjectsScenario = {}): { ProjectDetails: ProjectDetailsModule; ProjectActions: ProjectActionsModule } {
  const work = async () => {
    await wait(20);
    if (scenario.fails) throw new Error(scenario.fails);
  };
  const removed = new Set<string>();
  const marks: Record<string, ProjectInfo["mark"]> = { "harbor-api": { kind: "lucide", value: "server", color: "blue" }, orchard: { kind: "emoji", value: "🌱" } };
  const details = kept<ProjectInfo | null>((server, id) => {
    const project = client().projects().find((entry) => entry.server === server && entry.id === id);
    if (!project) return null;
    return { title: project.title, path: project.path, mark: marks[project.title] ?? null, file: null, picture: null, pinned: project.title === "harbor-api", archived: false, threads: 4, ...scenario.details };
  });
  const change = async (server: string, project: string, next: Partial<ProjectInfo>) => {
    await work();
    details.put(server, project, { ...details.now(server, project)!, ...next });
  };
  let folders: ProjectFolder[] = [
    { path: "/work/harbor-api", shown: ".", name: "harbor-api", state: "git", fixed: true, offered: false },
    { path: "/work/harbor-api/clients/js", shown: "clients/js", name: "js", state: "git", fixed: true, offered: false },
    { path: "/work/harbor-docs", shown: "/work/harbor-docs", name: "harbor-docs", state: "plain", fixed: false, offered: false },
    { path: "/work/harbor-old", shown: "/work/harbor-old", name: "harbor-old", state: "missing", fixed: false, offered: false },
    { path: "/work/harbor-web", shown: "/work/harbor-web", name: "harbor-web", state: "git", fixed: false, offered: true },
  ];
  let layout = scenario.layout ?? [];
  const defaults: ActionRow[] = [action("install", "Install", "bun install", { icon: "configure", onWorktree: true, waits: true })];
  const own: ActionRow[] = [
    ...defaults,
    action("test", "Test", "bun test", { icon: "test", keys: "alt+t" }),
    action("dev", "Dev server", "bun run dev --port 5173", { preview: "http://localhost:5173", openPreview: true, stopOnSettle: true }),
    action("clean", "Clean up", "docker compose down", { icon: "configure", onSettle: true }),
  ];
  const lists = kept<ActionList>((_, project) => ({
    rows: project ? own : defaults,
    own: project !== null,
    declared: project ? [action("lint", "Lint", "bun run lint --fix", { icon: "lint" })] : [],
    fileProblem: project ? (scenario.fileProblem ?? null) : null,
  }));
  const problem = (draft: ActionDraft) => {
    if (!draft.name.trim()) return { field: "name", text: "Enter a name." } as const;
    if (!draft.command.trim()) return { field: "command", text: "Enter a command." } as const;
    if (draft.preview.trim() && !/^https?:\/\//.test(draft.preview.trim())) return { field: "preview", text: "Enter an address that starts with http:// or https://." } as const;
    return null;
  };
  return {
    ProjectDetails: {
      now: details.now,
      onChange: details.onChange,
      group(server, project, all, rules) {
        const known = details.now(server, project);
        if (!known) return null;
        const one = (at: string, id: string) => ({ server: at, project: id, path: details.now(at, id)?.path ?? known.path, checkout: `${at}:${known.path}`, threads: details.now(at, id)?.threads ?? 0 });
        const own = one(server, project);
        const alone = all === "separate" || rules.some((rule) => rule.grouping === "separate" && rule.checkout.endsWith(`:${known.path}`));
        const other = client().connections().find((entry) => entry.server !== server)?.server;
        const twin = scenario.twin && other && !alone && !removed.has(other) ? [{ ...one(other, project), threads: 3 }] : [];
        return { title: known.title, pinned: known.pinned, archived: known.archived, checkouts: [own, ...twin] };
      },
      rename: (server, project, title) => change(server, project, { title }),
      setMark: (server, project, mark) => change(server, project, { mark, file: null, picture: null }),
      setPicture: (server, project, file) => change(server, project, { mark: null, file }),
      markProblem: (kind, value) => {
        const signs = [...value.trim()];
        if (kind === "monogram" && (signs.length === 0 || signs.length > 2)) return "Enter one or two letters.";
        if (kind === "emoji" && !/\p{Extended_Pictographic}/u.test(value)) return "Enter one emoji.";
        return null;
      },
      async pictures(_server, _project, query) {
        await work();
        const files = ["public/favicon.svg", "assets/logo.png", "docs/images/harbor.png", ...Array.from({ length: scenario.pictures ?? 0 }, (_, index) => `assets/generated/picture-${index}.png`)];
        return files.filter((path) => path.includes(query.trim().toLowerCase())).map((path) => ({ path, name: path.slice(path.lastIndexOf("/") + 1) }));
      },
      setPinned: (server, project, pinned) => change(server, project, { pinned }),
      setArchived: (server, project, archived) => change(server, project, { archived }),
      async remove(server, project) {
        await work();
        removed.add(server);
        details.put(server, project, null);
      },
      async folders() {
        await wait(20);
        return folders;
      },
      async addFolder(_server, _project, path) {
        await work();
        const name = path.replace(/\/+$/, "").split("/").pop()!;
        folders = folders.some((folder) => folder.path === path) ? folders.map((folder) => (folder.path === path ? { ...folder, offered: false } : folder)) : [...folders, { path, shown: path, name, state: "plain", fixed: false, offered: false }];
        return folders;
      },
      async removeFolder(_server, _project, path) {
        await work();
        folders = folders.filter((folder) => folder.path !== path);
        return folders;
      },
      beside: () => "/work/",
      async browse(_server, path) {
        await wait(20);
        if (path !== "/work/") return { folders: [], up: "/work/", missing: path !== "/" };
        return { folders: ["harbor-api", "harbor-docs", "harbor-old", "harbor-web", "paper-lantern"].map((name) => ({ name, path: `/work/${name}` })), up: "/", missing: false };
      },
      async layout() {
        await wait(20);
        return layout;
      },
      async approve(_server, _project, kind, _command, approved) {
        await work();
        layout = layout.map((entry) => (entry.kind === kind ? { ...entry, approved } : entry));
        return layout;
      },
    },
    ProjectActions: {
      now: lists.now,
      onChange: lists.onChange,
      problem,
      async save(server, project, id, draft) {
        await work();
        const now = lists.now(server, project);
        const next = { id: id ?? draft.name.toLowerCase().replace(/[^a-z0-9]+/g, "-"), ...draft };
        // One action at most runs for a new worktree, and one when the thread settles.
        const rest = now.rows.map((row) => ({ ...row, onWorktree: row.onWorktree && !next.onWorktree, onSettle: row.onSettle && !next.onSettle }));
        lists.put(server, project, {
          ...now,
          own: project !== null,
          rows: id ? rest.map((row) => (row.id === id ? next : row)) : [...rest, next],
          declared: now.declared.filter((row) => row.name !== next.name),
        });
      },
      async remove(server, project, id) {
        await work();
        const now = lists.now(server, project);
        lists.put(server, project, { ...now, own: project !== null, rows: now.rows.filter((row) => row.id !== id) });
      },
      async reset(server, project) {
        await work();
        lists.put(server, project, { ...lists.now(server, project), own: false, rows: lists.now(server, null).rows });
      },
    },
  };
}
