// Where a new chat will work: the project's own folder, a worktree it shares, or a new one.
import { cleanup, computed, signal, Storage, untracked, type Accessor, type Signal } from "nsh";

export interface WorkspaceChoice {
  /** `worktree`: a new worktree is made for the chat. */
  mode: "local" | "worktree";
  /** The branch to work on, or the one a new worktree starts from. Null: not known, so the current one. */
  branch: string | null;
  /** The branch above exists only on the remote. */
  remoteBranch: boolean;
  /** An existing worktree to work in instead of the project's folder. */
  worktreePath: string | null;
  /** A new worktree starts from the branch as it is on the remote. */
  startFromOrigin: boolean;
  /** Of a project with several repositories: the folders that get a worktree. Null: the user chose none, the server decides. */
  repositories: readonly string[] | null;
  /** Of a project that is no repository itself: the branch its repositories start from where they have it. Null: each from its default one. */
  repositoriesBranch: string | null;
}

/** What the server says applies while the user chose nothing else. */
interface WorkspaceDefaults {
  server: string;
  projectId: string | null;
  mode: "local" | "worktree";
  /** The branch that is checked out where the chat would work. */
  current: string | null;
  startFromOrigin: boolean;
  /** What a new worktree starts from. */
  base: string | null;
  /** The repositories a project has besides its own folder. */
  repositories: readonly string[];
}

/** Of more repositories than this the server takes none by itself. */
const ALL_UP_TO = 8;
const KEPT = "vanish.worktree-repositories";
const BRANCHES = "vanish.worktree-repositories-branch";
const UNSENT = "vanish.workspace-choices";

/** Of the new chats that are not sent. They are there again after a restart. */
const choices = signal<ReadonlyMap<string, Partial<WorkspaceChoice>>>(new Map());
/** What the pickers on screen know, each about the project it shows. */
const providers = signal<readonly Accessor<WorkspaceDefaults | null>[]>([]);
/** What was known last: a message can still be on its way when its picker is gone. */
const last = new Map<string, WorkspaceDefaults>();
/** The repositories chosen last, by project. They stay on this device. */
const kept = signal<Readonly<Record<string, readonly string[]>>>({});
/** The branch typed for them, by project. It stays on this device too. */
const branches = signal<Readonly<Record<string, string>>>({});
const keyOf = (server: string, projectId: string | null) => `${server}/${projectId ?? ""}`;

function load<T>(name: string, into: Signal<Readonly<Record<string, T>>>) {
  void Storage.getItem(name)
    .then((stored) => stored && into.update((now) => ({ ...(JSON.parse(stored) as Record<string, T>), ...now })))
    .catch((error) => console.warn(`${name} could not be read`, error));
}
export const choicesLoaded = Storage.getItem(UNSENT)
  // What was chosen before the read finished wins.
  .then((stored) => stored && choices.update((now) => new Map([...(JSON.parse(stored) as [string, Partial<WorkspaceChoice>][]), ...now])))
  .catch((error) => console.warn("the choices of unsent chats could not be read", error));

function put(next: ReadonlyMap<string, Partial<WorkspaceChoice>>) {
  choices.set(next);
  void Storage.setItem(UNSENT, JSON.stringify([...next])).catch((error) => console.warn("the choices of unsent chats could not be saved", error));
}
load(KEPT, kept);
load(BRANCHES, branches);

function keep<T>(name: string, all: Signal<Readonly<Record<string, T>>>, key: string, value: T) {
  all.update((now) => ({ ...now, [key]: value }));
  void Storage.setItem(name, JSON.stringify(untracked(all))).catch((error) => console.warn(`${name} could not be saved`, error));
}

/** Applies what `read` says to the choices of its project, until the component that calls this goes away. */
export function provideDefaults(read: () => WorkspaceDefaults | null) {
  const defaults = computed(read);
  providers.update((all) => [...all, defaults]);
  cleanup(() => providers.update((all) => all.filter((each) => each !== defaults)));
}

function known(key: string): WorkspaceDefaults | undefined {
  for (const read of providers()) {
    const now = read();
    if (now && keyOf(now.server, now.projectId) === key) {
      last.set(key, now);
      return now;
    }
  }
  return last.get(key);
}

/** The existing worktree a new chat was told to work in. It does not depend on what the server says. Reactive. */
export const chosenWorktree = (server: string, projectId: string | null) => choices().get(keyOf(server, projectId))?.worktreePath ?? null;

/** The repositories a new worktree chat gets: null while the user has to choose. Reactive. */
export function chosenRepositories(server: string, projectId: string | null): readonly string[] | null {
  const key = keyOf(server, projectId);
  const all = known(key)?.repositories ?? [];
  return picked(key) ?? (all.length > ALL_UP_TO ? null : all);
}

/** What the user chose, now or for the last chat of the project, as far as it is still there. */
function picked(key: string): readonly string[] | null {
  const all = known(key)?.repositories ?? [];
  return choices().get(key)?.repositories ?? kept()[key]?.filter((path) => all.includes(path)) ?? null;
}

/** What the first message of a new chat is sent with. Reactive. */
export function workspaceChoice(server: string, projectId: string | null): WorkspaceChoice {
  const key = keyOf(server, projectId);
  const own = choices().get(key);
  const from = known(key);
  const mode = own?.mode ?? from?.mode ?? "local";
  return {
    mode,
    // Another program can check something out meanwhile: what the folder is on now counts.
    branch: (mode === "worktree" ? (own?.branch ?? from?.base) : (from?.current ?? own?.branch)) ?? null,
    remoteBranch: own?.remoteBranch ?? false,
    worktreePath: own?.worktreePath ?? null,
    startFromOrigin: own?.startFromOrigin ?? from?.startFromOrigin ?? false,
    repositories: mode === "worktree" ? picked(key) : null,
    repositoriesBranch: (mode === "worktree" && branches()[key]) || null,
  };
}

/** Automatic placement must leave an explicit branch or worktree choice alone. */
export const hasWorkspaceChoice = (server: string, projectId: string | null) => choices().has(keyOf(server, projectId));

export function setWorkspaceChoice(server: string, projectId: string | null, change: Partial<WorkspaceChoice>) {
  const key = keyOf(server, projectId);
  const next = new Map(untracked(choices));
  next.set(key, { ...next.get(key), ...change });
  put(next);
}

export function chooseRepositories(server: string, projectId: string | null, repositories: readonly string[]) {
  setWorkspaceChoice(server, projectId, { repositories });
  keep(KEPT, kept, keyOf(server, projectId), repositories);
}

/** The branch typed for the repositories of a project, "" while there is none. Reactive. */
export const repositoriesBranch = (server: string, projectId: string | null) => branches()[keyOf(server, projectId)] ?? "";
export const setRepositoriesBranch = (server: string, projectId: string | null, branch: string) => keep(BRANCHES, branches, keyOf(server, projectId), branch.trim());

/** Back to the start, once the chat is made. */
export function clearWorkspaceChoice(server: string, projectId: string | null) {
  const next = new Map(untracked(choices));
  if (next.delete(keyOf(server, projectId))) put(next);
}
