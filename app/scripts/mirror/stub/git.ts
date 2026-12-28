// Stand-in for app/ext/vanish-native/src/git.rs: the same names and types, over invented repositories.
import type { ListChange } from "./types";
import { changes, menu, NO_ORIGIN, notices, question, quickAction, quiet, type Status } from "./git-logic";

export interface GitPlace {
  server: string;
  thread?: string | null;
  project?: string | null;
  worktree?: string | null;
  folder?: string | null;
}
export type GitActionKind = "commit" | "commitPush" | "push" | "pull" | "sync";
export interface GitAction { kind: GitActionKind; label: string; reason?: string | null }
export interface GitMenuLine { kind: GitActionKind; label: string; reason?: string | null }
export interface GitNotice { error: boolean; text: string }
export interface GitLines { label: string; insertions: number; deletions: number }
export interface GitChanges { /** "Uncommitted" or "vs main". */ label: string; insertions: number; deletions: number; byKind: boolean; breakdown: GitLines[] }
interface GitRunning { text: string; output?: string | null; startedAt?: number | null; cancellable: boolean }
interface GitDone { title: string; description?: string | null }
export interface CheckoutState {
  folder?: string | null;
  gitHomes: boolean;
  name: string;
  ready: boolean;
  repository: boolean;
  branch?: string | null;
  movedFrom?: string | null;
  uncommitted: boolean;
  holdsRepositories: boolean;
  quiet: boolean;
  counts: boolean;
  initializing: boolean;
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
  message?: string | null;
  newBranch: boolean;
  chosenFiles: boolean;
}
export interface GitQuestion { title: string; text: string; go: string; noBranch?: string | null }
interface CommitState {
  name: string; branch?: string | null; isDefault: boolean; loading: boolean; error?: string | null;
  total: number; chosen: number; insertions: number; deletions: number;
}
export interface CommitFile { path: string; insertions: number; deletions: number; chosen: boolean }
interface BranchesState {
  loading: boolean; error?: string | null;
  line?: string | null;
  create?: string | null;
  held: boolean;
}
export interface Branch { name: string; badge?: "current" | "worktree" | "remote" | "default" | null; remote: boolean; held: boolean }
export interface PickedBranch { worktreePath?: string | null }
interface PreviousWorktree { branch?: string | null; path: string }
interface TrackedRepository { name: string; path: string; place?: string | null }
export interface WorkspaceState {
  ready: boolean;
  offered: boolean;
  repository: boolean;
  branch?: string | null;
  fixedName?: string | null;
  fixedPath?: string | null;
  previous?: PreviousWorktree | null;
  worktreeByDefault: boolean;
  fromOriginByDefault: boolean;
  base?: string | null;
  repositories: TrackedRepository[];
  reading: boolean;
}
export interface ChatRepository { path: string; name: string; detail: string; failed: boolean; insertions: number; deletions: number; pinned: boolean }
interface RepositoriesState { shown: ChatRepository[]; others: TrackedRepository[]; open: boolean; explains: boolean; reading: boolean; ownFolder: boolean; adding?: string | null; offered: boolean }
export interface WorktreeCommand { kind: "create" | "remove"; command: string; approved: boolean }
export interface LeftWorktree { folder: string; path: string; lost: string[] }

export interface SampleFile { path: string; insertions: number; deletions: number }
export interface SampleBranch { name: string; remote: boolean; worktree?: string | null }
export interface SampleRepository {
  server: string; folder: string; repository: boolean; branch?: string | null; defaultBranch: string; origin: boolean; upstream: boolean; ahead: number; behind: number;
  files: SampleFile[]; comparedWith?: string | null; insertions: number; deletions: number; branches: SampleBranch[];
}
export interface SampleChat { server: string; thread: string; project: string; worktree?: string | null; branch?: string | null; running: boolean; ran: boolean; updatedAt: number }
interface SampleProject { server: string; project: string; folder: string; repositories: TrackedRepository[]; worktreeByDefault: boolean; fromOriginByDefault: boolean; scratch?: boolean | null; commands: WorktreeCommand[] }
export interface GitSample {
  homes?: string | null;
  upload?: string | null;
  repositories?: SampleRepository[]; chats?: SampleChat[]; projects?: SampleProject[];
  fail?: string | null;
  pauseAt?: string | null; pauseOutput?: string | null;
  unread?: boolean | null; statusError?: string | null; away?: boolean | null;
}

const repositories = new Map<string, SampleRepository>(), chats = new Map<string, SampleChat>(), projects = new Map<string, SampleProject>();
const running = new Map<string, GitRunning>(), done = new Map<string, GitDone>(), excluded = new Map<string, Set<string>>(), switching = new Map<string, string>(), pins = new Map<string, Set<string>>();
const canceled = new Set<string>(), initializing = new Set<string>(), adding = new Map<string, string>();
let fail: string | null = null, pauseAt = "", pauseOutput: string | null = null, unread = false, away = false, statusError: string | null = null, now = 1;
/** Every command that went out, for tests. */
const sent: { command: string; value: unknown }[] = [];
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
    folder, name: nameOf(folder), ready: status !== null, repository: status?.repository ?? folder !== null, branch: switching.get(key) ?? status?.branch ?? null,
    movedFrom: chat && !chat.worktree && !place.folder && chat.branch && status?.branch && chat.branch !== status.branch ? chat.branch : null, uncommitted: (status?.files.length ?? 0) > 0,
    holdsRepositories: status?.repository === false && (projectOf(place)?.repositories.length ?? 0) > 0, initializing: initializing.has(key), switching: switching.has(key), action: quickAction(status, busy, !away), menu: menu(status, busy, !away), notices: notices(status, error), changes: changes(status), error, running: running.get(key) ?? null, done: done.get(key) ?? null,
  };
  const still = quiet(chat?.ran ?? false, state);
  return { ...state, gitHomes: state.repository && !away, quiet: still, counts: !still || state.action.reason === NO_ORIGIN };
}
/** What was done stays in the place of the button for ten seconds. */
const finished = (key: string, title: string, description: string | null) => { const it = { title, description }; done.set(key, it); setTimeout(() => { if (done.get(key) === it && done.delete(key)) post(); }, 10_000); post(); };
const taken = () => { const text = fail; fail = null; return text; };
const change = (key: string, patch: Partial<SampleRepository>) => { repositories.set(key, { ...repositories.get(key)!, ...patch }); post(); };

export class Checkout {
  dispose() {}
  constructor(private place: GitPlace) {}
  now(): CheckoutState { return stateOf(this.place); }
  onChange(listener: (state: CheckoutState) => void): () => void { return watch(() => stateOf(this.place), listener); }
}

export interface GitRemoteOption { value: string; label: string }
export interface GitMirrorRow { name: string; label: string; commit?: string | null }
export interface GitMirrorReport {
  title: string; warning: boolean; branches: number; detail?: string | null; lastError?: string | null;
}
export interface GitRemoteInfo {
  show: boolean; options: GitRemoteOption[]; readyToCompare: boolean;
  primary?: string | null; mirror?: string | null; chosenPrimary?: string | null; chosenMirror?: string | null;
  warning?: string | null; report?: GitMirrorReport | null; missing?: string | null; blocked?: string | null;
  largeFilesError?: string | null; download?: string | null; upload?: string | null; askDownload: boolean;
}
export interface GitRemoteState {
  folder: string; revision: number; busy: boolean; error?: string | null; info?: GitRemoteInfo | null;
}

let homes = "plain", generation = 0;
const choices = new Map<string, { primary: string | null; mirror: string | null }>();
const downloaded = new Set<string>();
const panels = new Map<string, { count: number; revision: number; folder: string; compared: boolean }>();
const selected = (key: string) => choices.get(key) ?? (homes === "plain" || homes === "unconfigured"
  ? { primary: null, mirror: null } : { primary: "gitea", mirror: "origin" });
function reread(key: string, compare: boolean) {
  const panel = panels.get(key);
  if (!panel) return;
  panel.revision = ++generation;
  if (compare) {
    panel.compared = !!selected(key).mirror;
    if (panel.compared) sent.push({ command: "compareMirror", value: { cwd: panel.folder } });
  }
  post();
}
function mirrorReport(): GitMirrorReport {
  switch (homes) {
    case "own": return { title: "Mirror has commits of its own", warning: true, branches: 1, detail: "The next sync will remove commits found only on the mirror. Keep them on a new local branch first.", lastError: "The mirror rejected the last update." };
    case "behind": return { title: "Mirror is behind", warning: true, branches: 1 };
    case "catching-up": return { title: "Mirror is catching up", warning: false, branches: 1 };
    case "unknown": return { title: "Could not compare", warning: true, branches: 1, detail: "Local history is incomplete." };
    case "unavailable": return { title: "Could not compare", warning: true, branches: 0, detail: "The mirror did not respond." };
    default: return { title: "In sync", warning: false, branches: 0 };
  }
}
export class GitRemotes {
  private readonly key: string;
  private readonly folder: string;
  private readonly stops: (() => void)[] = [];
  constructor(place: GitPlace) {
    this.key = keyOf(place);
    this.folder = folderOf(place) ?? "";
    const panel = panels.get(this.key);
    if (panel) panel.count++;
    else {
      panels.set(this.key, { count: 1, revision: 0, folder: this.folder, compared: false });
      this.refresh();
    }
  }
  dispose() {
    for (const stop of this.stops) stop();
    const panel = panels.get(this.key);
    if (panel && --panel.count === 0) panels.delete(this.key);
  }
  onChange(listener: (state: GitRemoteState) => void): () => void {
    const stop = watch(() => this.now(), listener);
    this.stops.push(stop);
    return stop;
  }
  now(): GitRemoteState {
    const base = { folder: this.folder, revision: panels.get(this.key)?.revision ?? 0, busy: false };
    if (!this.folder || away) return { ...base, error: away ? "Not connected." : "No checkout is selected." };
    const { primary, mirror } = selected(this.key);
    const plain = homes === "plain";
    const options = !plain || repositories.get(this.key)?.origin ? [{ value: "origin", label: "origin · github.com" }] : [];
    if (!plain) options.push({ value: "gitea", label: "gitea · git.harbor.test:3000" });
    const label = (name: string | null) => options.find((option) => option.value === name)?.label ?? null;
    return { ...base, info: {
      show: !plain || !!primary, options, chosenPrimary: primary, chosenMirror: mirror,
      primary: label(primary ?? "origin"), mirror: label(mirror), report: panels.get(this.key)?.compared ? mirrorReport() : null,
      readyToCompare: !!mirror && !panels.get(this.key)?.compared,
      warning: primary && primary !== "origin" ? `Vanish pushes to ${primary}. Git would push to origin.` : null,
      missing: plain || downloaded.has(this.key) ? null : "2 large files missing · 12.5 MB",
      download: plain ? null : "https://assets.harbor.test/harbor-api/info/lfs",
      upload: plain ? null : "https://git.harbor.test:3000/harbor-api/info/lfs",
      askDownload: !plain,
    } };
  }
  refresh() { reread(this.key, true); }
  branch(index: number): GitMirrorRow | null {
    if (index !== 0 || !this.now().info?.report?.branches) return null;
    if (homes === "own" || homes === "unknown") return { name: "feature/billing", label: homes === "own" ? "Only on mirror" : "History unknown", commit: "a".repeat(12) };
    return { name: "main", label: homes === "behind" ? "Behind" : "Catching up" };
  }
  private check(revision: number) {
    if (away || panels.get(this.key)?.revision !== revision) throw new Error("The repository changed. Review the refreshed details and try again.");
    const why = taken();
    if (why) throw new Error(why);
  }
  async save(revision: number, primary: string, mirror: string) {
    this.check(revision);
    if (mirror && (!primary || primary === mirror)) throw new Error("Choose a primary remote and a different mirror, or use Git defaults.");
    const pair = { primary: primary || null, mirror: mirror || null };
    sent.push({ command: "setHomes", value: { cwd: this.folder, ...pair } });
    const before = selected(this.key);
    if (before.primary !== pair.primary || before.mirror !== pair.mirror) panels.get(this.key)!.compared = false;
    choices.set(this.key, pair);
    reread(this.key, false);
  }
  async rescue(revision: number, index: number, local: string) {
    this.check(revision);
    const branch = this.branch(index), repo = repositories.get(this.key)!;
    if (!branch?.commit || repo.branches.some((b) => b.name === local)) throw new Error("Choose a new branch name and check the mirror commit.");
    sent.push({ command: "rescueMirror", value: { cwd: this.folder, mirror: selected(this.key).mirror, branch: branch.name, oid: "a".repeat(40), local } });
    change(this.key, { branches: [...repo.branches, { name: local, remote: false }] });
    reread(this.key, false);
  }
  async download(revision: number, approved: boolean) {
    this.check(revision);
    if (!approved || !this.now().info?.missing) throw new Error("Confirm the download address.");
    sent.push({ command: "downloadLargeFiles", value: { cwd: this.folder, confirmation: "download-assets" } });
    downloaded.add(this.key);
    reread(this.key, false);
  }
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
  return { worktreePath: place.worktree ?? null };
}
const lostIn = (at: SampleRepository | undefined) => (at?.files.length ? [`${nameOf(at.folder)}: has uncommitted changes (${at.files.length} ${at.files.length === 1 ? "file" : "files"})`] : []);
let upload: string | null = null;

export class GitPush {
  private consumed = false;
  private readonly key: string;
  private readonly branch: string | null;
  private readonly destination: string | null = upload;

  constructor(private place: GitPlace, private run: GitRun) {
    this.key = keyOf(place);
    this.branch = statusOf(place)?.branch ?? null;
  }

  address(): string | null { return this.consumed ? null : this.destination; }
  dispose() { this.consumed = true; }
  async proceed(approved: boolean): Promise<boolean> {
    if (this.consumed) throw new Error("Review this push again.");
    this.consumed = true;
    if (!approved) return false;
    if (keyOf(this.place) !== this.key || (statusOf(this.place)?.branch ?? null) !== this.branch) throw new Error("The checkout changed. Review the push again.");
    if (this.destination !== upload) throw new Error("The upload address changed. Review the push again.");
    return perform(this.place, this.run, this.destination !== null);
  }
}

async function perform(place: GitPlace, run: GitRun, lfsApproved: boolean): Promise<boolean> {
  const key = keyOf(place), all = statusOf(place)?.files ?? [], files = run.chosenFiles ? chosenOf(place) : all, at = () => repositories.get(key)!, branch = at().branch!;
  sent.push({ command: "run", value: { action: run.action, message: run.message ?? null, newBranch: run.newBranch, files: files.length === all.length ? null : files.map((file) => file.path), branch, lfsApproved } });
  canceled.delete(key); done.delete(key);
  const pushes = run.action === "push" || run.action === "commitPush", commits = run.action !== "push" && files.length > 0;
  const steps = ["Starting source control action...", ...(run.newBranch ? ["Preparing feature branch..."] : []), ...(commits && !run.message ? ["Generating commit message..."] : []), ...(commits ? ["Committing..."] : []), ...(pushes ? ["Pushing..."] : [])];
  for (const text of steps) { await step(key, text, pushes); if (canceled.has(key)) { running.delete(key); post(); return false; } }
  running.delete(key);
  const why = taken(); if (why) { post(); throw why; }
  if (run.newBranch) change(key, { branch: "feature/update", upstream: false, ahead: 0, behind: 0, branches: [...at().branches, { name: "feature/update", remote: false }] });
  if (commits) { change(key, { files: at().files.filter((file) => !files.includes(file)), ahead: at().ahead + 1 }); excluded.delete(key); }
  if (pushes) {
    change(key, { ahead: 0, upstream: true });
    reread(key, true);
  }
  const subject = run.message?.split("\n")[0] ?? "Limit how often one key may call the public routes";
  finished(key, pushes ? `Pushed ${commits ? "3f9c2ab " : ""}to origin/${at().branch}` : "Committed 3f9c2ab", commits ? subject : null);
  return true;
}

export const Git = {
  async init(place: GitPlace): Promise<void> {
    sent.push({ command: "init", value: folderOf(place) });
    const key = keyOf(place); initializing.add(key); post(); await paused("Initializing", key); initializing.delete(key); const why = taken(); post(); if (why) throw why;
    repositories.set(key, { server: place.server, folder: folderOf(place)!, repository: true, branch: "main", defaultBranch: "main", origin: false, upstream: false, ahead: 0, behind: 0, files: [], insertions: 0, deletions: 0, branches: [{ name: "main", remote: false }] }); post();
  },
  async reviewPush(place: GitPlace, run: GitRun): Promise<GitPush> {
    if (run.action !== "push" && run.action !== "commitPush") throw new Error("This action does not push.");
    return new GitPush(place, run);
  },
  async run(place: GitPlace, run: GitRun): Promise<boolean> {
    if (run.action === "push" || run.action === "commitPush") throw new Error("Review the push before continuing.");
    return perform(place, run, false);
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
      return { worktreePath: path };
    }
    return pick(place, name, picked.remote, false);
  },
  async createBranch(place: GitPlace, name: string): Promise<PickedBranch> { sent.push({ command: "createBranch", value: { name, folder: folderOf(place) } }); return pick(place, name, false, true); },
  async restoreBranch(place: GitPlace): Promise<void> { await pick(place, chatOf(place)!.branch!, false, false); },
  async layoutCommands(server: string, project: string): Promise<WorktreeCommand[]> { return projects.get(server + "/" + project)?.commands ?? []; },
  async approveLayoutCommands(server: string, project: string, commands: WorktreeCommand[]): Promise<void> {
    sent.push({ command: "approve", value: commands }); const why = taken(); if (why) throw why;
    const at = projects.get(server + "/" + project)!; projects.set(server + "/" + project, { ...at, commands: at.commands.map((item) => ({ ...item, approved: true })) });
  },
  async leftWorktree(server: string, thread: string): Promise<LeftWorktree | null> {
    const chat = chats.get(server + "/" + thread); if (!chat?.worktree) return null;
    return [...chats.values()].some((item) => item !== chat && samePath(item.worktree, chat.worktree)) ? null : { folder: nameOf(chat.worktree), path: chat.worktree, lost: await Git.worktreeLosses(server, chat.worktree) };
  },
  async worktreeLosses(server: string, path: string): Promise<string[]> { return statusError ? [`${nameOf(path)}: could not be checked (${statusError})`] : lostIn(repositories.get(server + "/" + path)); },
  async removeWorktree(server: string, project: string, path: string): Promise<void> { sent.push({ command: "removeWorktree", value: path }); const why = taken(); if (why) throw why; },
  sample(next: GitSample): void {
    if (next.homes != null) {
      homes = next.homes || "plain";
      choices.clear();
      downloaded.clear();
      for (const key of panels.keys()) reread(key, true);
    }
    if (next.upload != null) upload = next.upload || null;
    for (const item of next.repositories ?? []) repositories.set(item.server + "/" + item.folder, item);
    for (const item of next.chats ?? []) chats.set(item.server + "/" + item.thread, item);
    for (const item of next.projects ?? []) projects.set(item.server + "/" + item.project, item);
    if (next.fail !== undefined) fail = next.fail; if (next.pauseAt !== undefined) { pauseAt = next.pauseAt ?? ""; pauseOutput = next.pauseOutput ?? null; }
    if (next.unread != null) unread = next.unread; if (next.away != null) away = next.away; if (next.statusError !== undefined) statusError = next.statusError || null;
    post();
  },
  sent(): string { return JSON.stringify(sent.splice(0)); },
};
