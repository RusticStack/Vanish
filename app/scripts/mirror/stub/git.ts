// Stand-in for app/ext/vanish-native/src/git.rs: the same names and types, over invented repositories.
import type { ListChange } from "./types";
import { changes, menu, NO_ORIGIN, notices, question, quickAction, quiet, type Status } from "./git-logic";

/** Where Git works: the folder of a chat, or of the new chat of a project. */
export interface GitPlace {
  server: string;
  /** A chat; null for the new chat of a project. */
  thread?: string | null;
  project?: string | null;
  /** The worktree a new chat shares. */
  worktree?: string | null;
  /** Another repository than the one the chat works in. */
  folder?: string | null;
}
export type GitActionKind = "commit" | "commitPush" | "push" | "pull" | "sync";
export interface GitAction { kind: GitActionKind; label: string; /** Why it cannot be pressed now. */ reason?: string | null }
export interface GitMenuLine { kind: GitActionKind; label: string; reason?: string | null }
export interface GitNotice { error: boolean; text: string }
export interface GitLines { label: string; insertions: number; deletions: number }
export interface GitChanges { /** "Uncommitted" or "vs main". */ label: string; insertions: number; deletions: number; /** The lines can be told apart by what the files are: `Git.readFiles` has them read. */ byKind: boolean; /** Empty until they were read. */ breakdown: GitLines[] }
export interface GitRunning { text: string; /** The last line a hook wrote. */ output?: string | null; startedAt?: number | null; cancellable: boolean }
export interface GitDone { title: string; description?: string | null; at: number }
export interface CheckoutState {
  folder?: string | null;
  /** The folder's own name. */
  name: string;
  /** Its status was read. */
  ready: boolean;
  /** False once it is known that there is none. */
  repository: boolean;
  /** Null: no branch is checked out, or not known yet. */
  branch?: string | null;
  detached: boolean;
  isDefault: boolean;
  /** The branch the chat last ran on, when the folder is on another one now. */
  movedFrom?: string | null;
  uncommitted: boolean;
  /** Not a repository itself, but the project has others in it: none is made here. */
  holdsRepositories: boolean;
  /** Nothing to do yet: a chat that never ran in a clean folder. */
  quiet: boolean;
  /** The changes are counted, also while it is quiet. */
  counts: boolean;
  initializing: boolean;
  /** A branch is being checked out. */
  switching: boolean;
  action: GitAction;
  menu: GitMenuLine[];
  notices: GitNotice[];
  changes?: GitChanges | null;
  error?: string | null;
  running?: GitRunning | null;
  done?: GitDone | null;
}
export interface GitRun {
  action: GitActionKind;
  /** Null: written from the changes. */
  message?: string | null;
  newBranch: boolean;
  /** Only the files chosen in the commit dialog. */
  chosenFiles: boolean;
}
export interface GitQuestion { title: string; text: string; go: string; /** Why no new branch can be made for it. */ noBranch?: string | null }
export interface CommitState {
  name: string; branch?: string | null; isDefault: boolean; loading: boolean; error?: string | null;
  total: number; chosen: number; insertions: number; deletions: number;
}
export interface CommitFile { path: string; insertions: number; deletions: number; chosen: boolean }
export interface BranchesState {
  loading: boolean; error?: string | null;
  /** The line under the list. */
  line?: string | null;
  /** The name a new branch would get from what is typed. */
  create?: string | null;
  /** Some cannot be chosen while the agent runs. */
  held: boolean;
}
export interface Branch { name: string; badge?: "current" | "worktree" | "remote" | "default" | null; remote: boolean; held: boolean }
/** What a new chat works on after a branch was picked. */
export interface PickedBranch { branch: string; worktreePath?: string | null }
export interface PreviousWorktree { branch?: string | null; path: string }
export interface TrackedRepository { name: string; path: string; /** Where it lies in the project, when the name does not say that. */ place?: string | null }
export interface WorkspaceState {
  ready: boolean;
  /** A new chat may choose where it works. */
  offered: boolean;
  /** The project's own folder is a repository. */
  repository: boolean;
  /** The branch that is checked out where the chat would work. */
  branch?: string | null;
  /** Where a chat works that has begun. */
  fixedName?: string | null;
  fixedPath?: string | null;
  previous?: PreviousWorktree | null;
  worktreeByDefault: boolean;
  fromOriginByDefault: boolean;
  /** What a new worktree starts from unless another branch is chosen. */
  base?: string | null;
  repositories: TrackedRepository[];
  /** Its repositories are being read. */
  reading: boolean;
}
export interface ChatRepository { path: string; name: string; /** Its branch, or what is wrong. */ detail: string; failed: boolean; insertions: number; deletions: number; pinned: boolean }
export interface RepositoriesState { shown: ChatRepository[]; others: TrackedRepository[]; /** Others can be added at all. */ open: boolean; /** There is none yet, and the chat's own folder is no repository either. */ explains: boolean; reading: boolean; /** The chat has a folder of its own with a worktree of each. */ ownFolder: boolean; adding?: string | null; /** Whether there is anything to list. */ offered: boolean }
export interface WorktreeCommand { kind: "create" | "remove"; command: string; approved: boolean }
export interface LeftWorktree { folder: string; path: string; /** Deleting it loses changes. */ uncommitted: boolean }

// Invented data
export interface SampleFile { path: string; insertions: number; deletions: number }
export interface SampleBranch { name: string; remote: boolean; worktree?: string | null }
export interface SampleRepository {
  server: string; folder: string; repository: boolean; branch?: string | null; defaultBranch: string; origin: boolean; upstream: boolean; ahead: number; behind: number;
  files: SampleFile[]; comparedWith?: string | null; insertions: number; deletions: number; branches: SampleBranch[];
}
export interface SampleChat { server: string; thread: string; project: string; worktree?: string | null; branch?: string | null; running: boolean; ran: boolean; updatedAt: number }
export interface SampleProject { server: string; project: string; folder: string; repositories: TrackedRepository[]; worktreeByDefault: boolean; fromOriginByDefault: boolean; /** It holds the chats without a project. */ scratch?: boolean | null; commands: WorktreeCommand[] }
/** Repositories, chats and projects take the place of those with the same name; what is left out stays. */
export interface GitSample {
  repositories?: SampleRepository[]; chats?: SampleChat[]; projects?: SampleProject[];
  /** The next command fails with this. */
  fail?: string | null;
  /** Commands stop at this step until it is taken away with "". */
  pauseAt?: string | null; pauseOutput?: string | null;
  /** The status stays unread, or cannot be read. */
  unread?: boolean | null; statusError?: string | null; away?: boolean | null;
}

const repositories = new Map<string, SampleRepository>(), chats = new Map<string, SampleChat>(), projects = new Map<string, SampleProject>();
const running = new Map<string, GitRunning>(), done = new Map<string, GitDone>(), errors = new Map<string, string>(), excluded = new Map<string, Set<string>>(), switching = new Map<string, string>(), pins = new Map<string, Set<string>>();
const canceled = new Set<string>(), initializing = new Set<string>(), adding = new Map<string, string>();
let fail: string | null = null, pauseAt = "", pauseOutput: string | null = null, unread = false, away = false, statusError: string | null = null, now = 1;
/** Every command that went out, for tests. */
export const sent: { command: string; value: unknown }[] = [];
const watchers = new Set<() => void>();
let posted = false;
const post = () => { if (posted) return; posted = true; queueMicrotask(() => { posted = false; for (const watcher of [...watchers]) watcher(); }); };
const watch = <T>(read: () => T, listener: (value: T) => void) => { let held = JSON.stringify(read()); const watcher = () => { const next = read(), text = JSON.stringify(next); if (text !== held) { held = text; listener(next); } }; watchers.add(watcher); return () => void watchers.delete(watcher); };
const watchRows = (read: () => { key: string; row: unknown }[], listener: (change: ListChange) => void) => {
  let held = read().map((item) => ({ key: item.key, text: JSON.stringify(item.row) }));
  const watcher = () => {
    const next = read().map((item) => ({ key: item.key, text: JSON.stringify(item.row) }));
    const before = new Map(held.map((item) => [item.key, item.text]));
    const same = next.length === held.length && next.every((item, i) => item.key === held[i]!.key);
    const changed = next.filter((item) => before.has(item.key) && before.get(item.key) !== item.text).map((item) => item.key);
    const splices = same ? [] : [{ at: 0, removed: held.length, keys: next.map((item) => item.key) }];
    held = next;
    if (splices.length || changed.length) listener({ splices, changed });
  };
  watchers.add(watcher);
  return () => void watchers.delete(watcher);
};
const sleep = (ms: number) => new Promise<void>((go) => setTimeout(go, ms));
const paused = async (step: string, key: string) => { await sleep(1); while (pauseAt && step.startsWith(pauseAt)) { if (canceled.has(key)) return; await sleep(5); } };
const chatOf = (place: GitPlace) => (place.thread ? chats.get(place.server + "/" + place.thread) : undefined);
const projectOf = (place: GitPlace) => projects.get(place.server + "/" + (chatOf(place)?.project ?? place.project));
/** The chats without a project never get Git. */
const folderOf = (place: GitPlace) => place.folder ?? (projectOf(place)?.scratch ? null : (chatOf(place)?.worktree ?? place.worktree ?? projectOf(place)?.folder ?? null));
const keyOf = (place: GitPlace) => place.server + "/" + folderOf(place);
const nameOf = (folder: string | null) => folder?.split(/[\\/]/).filter(Boolean).pop() ?? "";
function statusOf(place: GitPlace): Status | null {
  const at = repositories.get(keyOf(place));
  if (unread || statusError || !at) return null;
  return { repository: at.repository, branch: at.branch ?? null, isDefault: at.branch === at.defaultBranch, origin: at.origin, upstream: at.upstream, ahead: at.ahead, behind: at.behind, files: at.repository ? at.files : [], branchChanges: at.comparedWith ? { base: at.comparedWith, insertions: at.insertions, deletions: at.deletions } : null };
}
function stateOf(place: GitPlace): CheckoutState {
  const key = keyOf(place), status = statusOf(place), chat = chatOf(place), folder = folderOf(place);
  const busy = running.has(key) || switching.has(key), error = statusError;
  const state = {
    folder, name: nameOf(folder), ready: status !== null, repository: status?.repository ?? folder !== null, branch: switching.get(key) ?? status?.branch ?? null, detached: !!status?.repository && status.branch === null,
    isDefault: status?.isDefault ?? false, movedFrom: chat && !chat.worktree && !place.folder && chat.branch && status?.branch && chat.branch !== status.branch ? chat.branch : null, uncommitted: (status?.files.length ?? 0) > 0,
    holdsRepositories: status?.repository === false && (projectOf(place)?.repositories.length ?? 0) > 0, initializing: initializing.has(key), switching: switching.has(key), action: quickAction(status, busy, !away), menu: menu(status, busy, !away), notices: notices(status, error), changes: changes(status), error, running: running.get(key) ?? null, done: done.get(key) ?? null,
  };
  const still = quiet(chat?.ran ?? false, state);
  return { ...state, quiet: still, counts: !still || state.action.reason === NO_ORIGIN };
}
/** What was done stays in the place of the button for ten seconds. */
const finished = (key: string, title: string, description: string | null) => { const at = Date.now(); done.set(key, { title, description, at }); setTimeout(() => { if (done.get(key)?.at === at && done.delete(key)) post(); }, 10_000); post(); };
const taken = () => { const text = fail; fail = null; return text; };
const change = (key: string, patch: Partial<SampleRepository>) => { repositories.set(key, { ...repositories.get(key)!, ...patch }); post(); };

export class Checkout {
  dispose() {}
  constructor(private place: GitPlace) {}
  now(): CheckoutState { return stateOf(this.place); }
  onChange(listener: (state: CheckoutState) => void): () => void { return watch(() => stateOf(this.place), listener); }
}
const chosenOf = (place: GitPlace) => { const out = excluded.get(keyOf(place)) ?? new Set<string>(); return (statusOf(place)?.files ?? []).filter((file) => !out.has(file.path)); };
export class CommitFiles {
  dispose() {}
  constructor(private place: GitPlace) {}
  now(): CommitState {
    const status = statusOf(this.place), chosen = chosenOf(this.place);
    return { name: nameOf(folderOf(this.place)), branch: status?.branch ?? null, isDefault: status?.isDefault ?? false, loading: status === null && !statusError, error: statusError, total: status?.files.length ?? 0, chosen: chosen.length, insertions: chosen.reduce((n, f) => n + f.insertions, 0), deletions: chosen.reduce((n, f) => n + f.deletions, 0) };
  }
  onState(listener: (state: CommitState) => void): () => void { return watch(() => this.now(), listener); }
  private rows() { const out = excluded.get(keyOf(this.place)) ?? new Set<string>(); return (statusOf(this.place)?.files ?? []).map((file) => ({ key: file.path, row: { ...file, chosen: !out.has(file.path) } })); }
  keys(): string[] { return this.rows().map((item) => item.key); }
  row(key: string): CommitFile | null { return this.rows().find((item) => item.key === key)?.row ?? null; }
  onChange(listener: (change: ListChange) => void): () => void { return watchRows(() => this.rows(), listener); }
  toggle(path: string) { const key = keyOf(this.place), out = new Set(excluded.get(key)); if (!out.delete(path)) out.add(path); excluded.set(key, out); post(); }
  toggleAll() { const key = keyOf(this.place), all = statusOf(this.place)?.files ?? []; excluded.set(key, chosenOf(this.place).length === all.length ? new Set(all.map((file) => file.path)) : new Set()); post(); }
  clear() { excluded.delete(keyOf(this.place)); post(); }
  retry() { statusError = null; post(); }
}
const PAGE = 100;
const plain = (text: string) => text.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
const cleanName = (text: string) => text.trim().replace(/\s+/g, "-");
function placed(item: TrackedRepository, project: string): TrackedRepository {
  const place = item.path.startsWith(project + "/") ? item.path.slice(project.length + 1) : null;
  return { ...item, place: place === item.name ? null : place };
}
const samePath = (a: string | null | undefined, b: string | null | undefined) => (a ?? "").replaceAll("\\", "/").toLowerCase() === (b ?? "").replaceAll("\\", "/").toLowerCase();
export class Branches {
  dispose() {}
  private query = ""; private pages = 1;
  constructor(private place: GitPlace, private forWorktree: boolean) {}
  private all() {
    const at = repositories.get(keyOf(this.place));
    if (!at?.repository || unread) return [];
    const local = new Set(at.branches.filter((b) => !b.remote).map((b) => b.name));
    const words = [plain(this.query.trim()), plain(cleanName(this.query))];
    const list = at.branches.filter((b) => !(b.remote && local.has(b.name.slice(b.name.indexOf("/") + 1)))).filter((b) => words.some((word) => plain(b.name).includes(word)));
    const rank = (b: SampleBranch) => (b.name === at.branch ? 0 : b.name === at.defaultBranch ? 1 : 2) * 2 + (b.remote ? 1 : 0);
    return list.map((b, i) => ({ b, i })).sort((x, y) => rank(x.b) - rank(y.b) || x.i - y.i).map(({ b }) => b);
  }
  private branch(b: SampleBranch): Branch {
    const at = repositories.get(keyOf(this.place))!, folder = folderOf(this.place), project = projectOf(this.place)?.folder ?? null;
    const elsewhere = !!b.worktree && !samePath(b.worktree, folder);
    const target = b.worktree ? (samePath(b.worktree, project) ? null : b.worktree) : b.name === at.defaultBranch ? null : (chatOf(this.place)?.worktree ?? null);
    const moves = !samePath(target, chatOf(this.place)?.worktree ?? null);
    return { name: b.name, badge: b.name === at.branch ? "current" : elsewhere ? "worktree" : b.remote ? "remote" : b.name === at.defaultBranch ? "default" : null, remote: b.remote, held: !this.forWorktree && moves && !!chatOf(this.place)?.running };
  }
  private rows() { return this.all().slice(0, this.pages * PAGE).map((b) => ({ key: b.name, row: this.branch(b) })); }
  now(): BranchesState {
    const all = this.all(), shown = Math.min(all.length, this.pages * PAGE), typed = cleanName(this.query);
    const exact = repositories.get(keyOf(this.place))?.branches.some((b) => b.name === typed);
    return { loading: unread, error: statusError, line: unread ? "Loading refs..." : statusError ? null : all.length === 0 ? "No refs found." : shown < all.length ? `Showing ${shown} of ${all.length} refs` : null, create: typed && !exact && !this.forWorktree ? typed : null, held: this.rows().some((item) => item.row.held) };
  }
  onState(listener: (state: BranchesState) => void): () => void { return watch(() => this.now(), listener); }
  keys(): string[] { return this.rows().map((item) => item.key); }
  row(key: string): Branch | null { return this.rows().find((item) => item.key === key)?.row ?? null; }
  onChange(listener: (change: ListChange) => void): () => void { return watchRows(() => this.rows(), listener); }
  search(query: string) { this.query = query; this.pages = 1; post(); }
  more() { if (this.pages * PAGE < this.all().length) { this.pages += 1; post(); } }
  retry() { statusError = null; post(); }
}
export class Workspace {
  dispose() {}
  constructor(private place: GitPlace) {}
  now(): WorkspaceState {
    const chat = chatOf(this.place), project = projectOf(this.place), at = project ? repositories.get(this.place.server + "/" + project.folder) : undefined;
    const used = chat?.worktree ?? this.place.worktree ?? null;
    const last = [...chats.values()].filter((item) => item.server === this.place.server && item.project === project?.project && item.worktree && !samePath(item.worktree, used)).sort((a, b) => b.updatedAt - a.updatedAt)[0];
    const repository = at?.repository ?? project !== undefined;
    return {
      ready: !unread && at !== undefined, offered: !chat && project !== undefined && (repository || project.repositories.length > 0), repository, branch: repositories.get(keyOf(this.place))?.branch ?? null, fixedName: chat && folderOf(this.place) ? (chat.worktree ? nameOf(chat.worktree) : "Local checkout") : null, fixedPath: chat ? folderOf(this.place) : null,
      previous: last ? { branch: last.branch, path: last.worktree! } : null, worktreeByDefault: project?.worktreeByDefault ?? false, fromOriginByDefault: project?.fromOriginByDefault ?? true,
      base: at?.repository ? (at.branches.some((b) => b.name === at.defaultBranch) ? at.defaultBranch : at.branch) : null, repositories: (project?.repositories ?? []).map((item) => placed(item, project!.folder)), reading: unread,
    };
  }
  onChange(listener: (state: WorkspaceState) => void): () => void { return watch(() => this.now(), listener); }
}
export class ChatRepositories {
  dispose() {}
  private key: string;
  constructor(private place: GitPlace) { this.key = place.server + "/" + (place.thread ?? "new/" + place.project); }
  now(): RepositoriesState {
    const project = projectOf(this.place), pinned = pins.get(this.key) ?? new Set<string>();
    const rows = (project?.repositories ?? []).map((tracked) => ({ tracked, at: repositories.get(this.place.server + "/" + tracked.path) }));
    // A chat in a worktree of one repository reaches the others only where it changed them.
    const inPlace = !(chatOf(this.place) ? chatOf(this.place)!.worktree : this.place.worktree), open = inPlace && rows.length > 0;
    const shown = rows.filter(({ tracked, at }) => (inPlace && pinned.has(tracked.path)) || (!!this.place.thread && (at?.files.length ?? 0) > 0));
    return {
      offered: open || shown.length > 0, open, explains: shown.length === 0 && open && statusOf(this.place)?.repository === false, reading: unread, ownFolder: false, adding: adding.get(this.key) ?? null,
      shown: shown.map(({ tracked, at }) => ({ ...tracked, detail: !at?.repository ? "Not a Git repository" : (at.branch ?? "Detached HEAD"), failed: false, insertions: at?.files.reduce((n, f) => n + f.insertions, 0) ?? 0, deletions: at?.files.reduce((n, f) => n + f.deletions, 0) ?? 0, pinned: pinned.has(tracked.path) })),
      others: (inPlace ? rows : []).filter((item) => !shown.includes(item)).map(({ tracked }) => placed(tracked, project!.folder)),
    };
  }
  onChange(listener: (state: RepositoriesState) => void): () => void { return watch(() => this.now(), listener); }
  /** Shows it with the chat. */
  async add(path: string) { pins.set(this.key, new Set([...(pins.get(this.key) ?? []), path])); post(); }
  remove(path: string) { pins.set(this.key, new Set([...(pins.get(this.key) ?? [])].filter((item) => item !== path))); post(); }
}
const step = async (key: string, text: string, cancellable: boolean) => { now += 1; running.set(key, { text, output: null, startedAt: Date.now(), cancellable }); post(); if (pauseAt && text.startsWith(pauseAt) && pauseOutput) running.set(key, { text: "Running pre-commit...", output: pauseOutput, startedAt: Date.now(), cancellable }); await paused(text, key); };
async function pick(place: GitPlace, name: string, remote: boolean, make: boolean): Promise<PickedBranch> {
  const key = keyOf(place), before = repositories.get(key)!, local = remote ? name.slice(name.indexOf("/") + 1) : name;
  switching.set(key, local); post();
  await paused("Switching", key);
  const why = taken();
  switching.delete(key);
  if (why) { post(); throw why; }
  const branches = before.branches.some((b) => b.name === local) ? before.branches : [...before.branches, { name: local, remote: false }];
  const chat = chatOf(place);
  if (chat) chats.set(place.server + "/" + place.thread, { ...chat, branch: local });
  change(key, { branch: local, branches, ...(make ? { upstream: false, ahead: 0, behind: 0 } : {}) });
  return { branch: local, worktreePath: place.worktree ?? null };
}
export const Git = {
  async init(place: GitPlace): Promise<void> {
    sent.push({ command: "init", value: folderOf(place) });
    const key = keyOf(place); initializing.add(key); post(); await paused("Initializing", key); initializing.delete(key); const why = taken(); post(); if (why) throw why;
    repositories.set(key, { server: place.server, folder: folderOf(place)!, repository: true, branch: "main", defaultBranch: "main", origin: false, upstream: false, ahead: 0, behind: 0, files: [], insertions: 0, deletions: 0, branches: [{ name: "main", remote: false }] }); post();
  },
  /** False when it was cancelled. */
  async run(place: GitPlace, run: GitRun): Promise<boolean> {
    const key = keyOf(place), all = statusOf(place)?.files ?? [], files = run.chosenFiles ? chosenOf(place) : all, at = () => repositories.get(key)!, branch = at().branch!;
    sent.push({ command: "run", value: { action: run.action, message: run.message ?? null, newBranch: run.newBranch, files: files.length === all.length ? null : files.map((file) => file.path), branch } });
    canceled.delete(key); done.delete(key);
    const pushes = run.action === "push" || run.action === "commitPush", commits = run.action !== "push" && files.length > 0;
    const steps = ["Starting source control action...", ...(run.newBranch ? ["Preparing feature branch..."] : []), ...(commits && !run.message ? ["Generating commit message..."] : []), ...(commits ? ["Committing..."] : []), ...(pushes ? ["Pushing..."] : [])];
    for (const text of steps) { await step(key, text, pushes); if (canceled.has(key)) { running.delete(key); post(); return false; } }
    running.delete(key);
    const why = taken(); if (why) { post(); throw why; }
    if (run.newBranch) change(key, { branch: "feature/update", upstream: false, ahead: 0, behind: 0, branches: [...at().branches, { name: "feature/update", remote: false }] });
    if (commits) { change(key, { files: at().files.filter((file) => !files.includes(file)), ahead: at().ahead + 1 }); excluded.delete(key); }
    if (pushes) change(key, { ahead: 0, upstream: true });
    const subject = run.message?.split("\n")[0] ?? "Limit how often one key may call the public routes";
    finished(key, pushes ? `Pushed ${commits ? "3f9c2ab " : ""}to origin/${at().branch}` : "Committed 3f9c2ab", commits ? subject : null);
    return true;
  },
  async pull(place: GitPlace): Promise<void> {
    sent.push({ command: "pull", value: folderOf(place) });
    const key = keyOf(place); done.delete(key); await step(key, "Pulling latest changes...", false); running.delete(key); const why = taken(); post(); if (why) throw why;
    const branch = repositories.get(key)!.branch; finished(key, "Pulled", `Updated ${branch} from origin/${branch}`); change(key, { behind: 0 });
  },
  keepRepositories(from: GitPlace, to: GitPlace): void {
    const [a, b] = [from, to].map((place) => place.server + "/" + (place.thread ?? "new/" + place.project));
    const added = pins.get(a!); pins.delete(a!); if (added) { pins.set(b!, added); post(); }
  },
  cancel(place: GitPlace): void { canceled.add(keyOf(place)); },
  /** Has everything on screen looked at again, when the user comes back to the window. */
  lookAgain(): void { sent.push({ command: "lookAgain", value: null }); },
  refresh(place: GitPlace): void { sent.push({ command: "refresh", value: folderOf(place) }); },
  /** Reads which files changed, for the summary by kind of file. Here they are always known. */
  async readFiles(_place: GitPlace): Promise<void> {},
  question(place: GitPlace, action: GitActionKind): GitQuestion | null { return question(statusOf(place), action); },
  async pickBranch(place: GitPlace, name: string): Promise<PickedBranch> {
    const at = repositories.get(keyOf(place))!, picked = at.branches.find((b) => b.name === name)!;
    sent.push({ command: "pickBranch", value: { name, folder: folderOf(place) } });
    const project = projectOf(place)!.folder, chat = chatOf(place);
    if (picked.worktree && !samePath(picked.worktree, folderOf(place))) {
      const path = samePath(picked.worktree, project) ? null : picked.worktree;
      if (chat) { chats.set(place.server + "/" + place.thread, { ...chat, branch: name, worktree: path }); post(); }
      return { branch: name, worktreePath: path };
    }
    return pick(place, name, picked.remote, false);
  },
  async createBranch(place: GitPlace, name: string): Promise<PickedBranch> { sent.push({ command: "createBranch", value: { name, folder: folderOf(place) } }); return pick(place, name, false, true); },
  /** Puts the chat's folder back on the branch the chat last ran on. */
  async restoreBranch(place: GitPlace): Promise<void> { await pick(place, chatOf(place)!.branch!, false, false); },
  async layoutCommands(server: string, project: string): Promise<WorktreeCommand[]> { return projects.get(server + "/" + project)?.commands ?? []; },
  async approveLayoutCommands(server: string, project: string, commands: WorktreeCommand[]): Promise<void> {
    sent.push({ command: "approve", value: commands }); const why = taken(); if (why) throw why;
    const at = projects.get(server + "/" + project)!; projects.set(server + "/" + project, { ...at, commands: at.commands.map((item) => ({ ...item, approved: true })) });
  },
  /** The worktree that no chat uses once this one is gone. */
  async leftWorktree(server: string, thread: string): Promise<LeftWorktree | null> {
    const chat = chats.get(server + "/" + thread); if (!chat?.worktree) return null;
    return [...chats.values()].some((item) => item !== chat && samePath(item.worktree, chat.worktree)) ? null : { folder: nameOf(chat.worktree), path: chat.worktree, uncommitted: (repositories.get(server + "/" + chat.worktree)?.files.length ?? 0) > 0 };
  },
  async removeWorktree(server: string, project: string, path: string): Promise<void> { sent.push({ command: "removeWorktree", value: path }); const why = taken(); if (why) throw why; },
  sample(next: GitSample): void {
    for (const item of next.repositories ?? []) repositories.set(item.server + "/" + item.folder, item);
    for (const item of next.chats ?? []) chats.set(item.server + "/" + item.thread, item);
    for (const item of next.projects ?? []) projects.set(item.server + "/" + item.project, item);
    if (next.fail !== undefined) fail = next.fail; if (next.pauseAt !== undefined) { pauseAt = next.pauseAt ?? ""; pauseOutput = next.pauseOutput ?? null; }
    if (next.unread != null) unread = next.unread; if (next.away != null) away = next.away; if (next.statusError !== undefined) statusError = next.statusError || null;
    post();
  },
  /** The commands that went out since the last call, as JSON. Only with invented data. */
  sent(): string { return JSON.stringify(sent.splice(0)); },
};
