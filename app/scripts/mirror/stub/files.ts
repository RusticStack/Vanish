// Stand-in of src/files/diff.rs: a comparison of the invented project.
import { invented, type InventedFile } from "./invented";
export * from "./explorer";
type ComparisonKind = "branch" | "workingTree" | "commit" | "turn" | "toolCall";
export interface ComparisonInput { server: string; folder: string; thread?: string | null; kind: ComparisonKind; base?: string | null; commit?: string | null; turn?: number | null; item?: string | null; repository?: string | null; ignoreWhitespace: boolean; open: boolean; hideTests: boolean }
type ComparisonPhase = "loading" | "ready" | "failed" | "raw";
interface RepositoryPart { path: string; name: string; place: string }
export interface ComparisonState { phase: ComparisonPhase; message?: string | null; notice?: string | null; refreshing: boolean; files: number; added: number; deleted: number; tests: number; anyOpen: boolean; base?: string | null; head?: string | null; title?: string | null; repositories: RepositoryPart[]; drawing: number; listing: number }
type FileStatus = "modified" | "added" | "deleted" | "renamed";
export interface DiffHeader { path: string; previous?: string | null; status: FileStatus; added: number; deleted: number; open: boolean; cut: boolean; whole: boolean; expandable: boolean; failure?: string | null }
type GapSide = "both" | "up" | "down";
interface DiffRow { file: number; note?: string | null; image: boolean; lines?: number | null; opens?: GapSide | null; steps: boolean }
export interface PathItem { id: string; label: string; children?: PathItem[]; expandable?: boolean }
type Side = "old" | "new";
export interface Quote { path: string; first: number; last: number; side: Side; line: number; label: string; chip: string; diff: string }
export interface DiffLines { path?: string | null; start: number; end: number }
interface DiffHit { index: number; file: number; path: string; side: Side; primary: boolean; line: number; start: number; end: number }
interface Found { hits: number; more: boolean; failure?: string | null }
type GapOpen = "all" | "up" | "down";
interface Commit { sha: string; subject: string; at: number }
export interface CommitList { commits: Commit[]; more: boolean }
interface TurnRow { number: number; at: number; files: number; lines: number }
export interface RefRow { name: string; remote?: string | null; remoteOnly: boolean }
interface ComparisonClass {
  state(): ComparisonState; onChange(listener: () => void): () => void; run(): Promise<void>; text(): string; tree(): PathItem[];
  header(index: number): DiffHeader | null; indexOf(path: string): number | null; row(index: number): DiffRow | null;
  setOpen(index: number, open: boolean): void; setAllOpen(open: boolean): void; setHideTests(hide: boolean): void; watch(on: boolean): void; setNear(index: number): void; reveal(path: string): number | null; retry(index: number): void; refresh(): void;
  openGap(row: number, open: GapOpen): Promise<void>; showWhole(index: number, whole: boolean): Promise<void>;
  quote(side: Side, start: number, end: number): Quote | null; relocate(path: string, diff: string, first: number, last: number): Quote | null;
  find(text: string, matchCase: boolean, word: boolean, regex: boolean): Promise<Found>; cancelFind(): void; hit(index: number): DiffHit | null; hitsIn(old: DiffLines[], fresh: DiffLines[]): DiffHit[]; passed(path: string, side: Side, line: number): number | null; dispose(): void;
}
interface Line { c: " " | "+" | "-"; o: number; n: number; t: string }
interface F { path: string; previous: string | null; status: FileStatus; added: number; deleted: number; lines: Line[]; changes: Line[]; all: Line[] | null; open: boolean; asked: boolean; failure: string | null }
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
const parse = (patch: string): Line[] => { const lines: Line[] = []; let o = 0, n = 0, on = false; for (const l of patch.split("\n")) { const h = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(l); if (h) { o = Number(h[1]) || 1; n = Number(h[3]) || 1; on = true; continue; } if (l.startsWith("diff --git")) on = false; if (!on || l.startsWith("\\") || l === "") continue; const c = l[0] as Line["c"]; lines.push({ c, o, n, t: l.slice(1) }); if (c !== "+") o++; if (c !== "-") n++; } return lines; };
const isTest = (path: string) => /(^|\/)(tests?|__tests__|fixtures)\/|\.(test|spec)\./.test(path);
const natural = (a: string, b: string) => a.toLowerCase().localeCompare(b.toLowerCase(), undefined, { numeric: true });
const order = (a: string, b: string) => { const x = a.split("/"), y = b.split("/"); for (let i = 0; ; i++) { const xl = i === x.length - 1, yl = i === y.length - 1; if (xl !== yl) return xl ? 1 : -1; const c = natural(x[i]!, y[i]!); if (c || xl) return c; } };
const status = (t: string): FileStatus => (t === "new" ? "added" : t === "deleted" ? "deleted" : t.startsWith("rename") ? "renamed" : "modified");
function big(count: number): InventedFile[] { return Array.from({ length: count }, (_, i) => { const body = Array.from({ length: 50 }, (_, j) => "-  old(" + i + ", " + j + ");\n+  const value" + j + " = compute(" + i + ", " + j + ");").join("\n"); const path = "src/area" + (i % 20) + "/file" + i + ".ts"; return { path, previousPath: null, changeType: "change", additions: 50, deletions: 50, patch: "@@ -1,50 +1,50 @@\n" + body + "\n" }; }); }
export class Comparison implements ComparisonClass {
  #input: ComparisonInput; #files: F[] = []; #shown: F[] = []; #listeners = new Set<() => void>(); #state: ComparisonState; #rows: DiffRow[] = []; #hunks: { f: number; before: number }[] = []; #text = ""; #hide: boolean; #hits: DiffHit[] = []; #over = false; #kick = () => {};
  #sides = new Map<string, Record<Side, DiffHit[]>>();
  constructor(input: ComparisonInput) { this.#input = input; this.#hide = input.hideTests; this.#state = { phase: "loading", refreshing: false, files: 0, added: 0, deleted: 0, tests: 0, anyOpen: false, base: null, head: null, repositories: [], drawing: 0, listing: 0 }; }
  state() { return this.#state; }
  onChange(listener: () => void) { this.#listeners.add(listener); return () => void this.#listeners.delete(listener); }
  #post(change: Partial<ComparisonState> = {}) { const shown = this.#shown; this.#state = { ...this.#state, files: shown.length, added: shown.reduce((s, f) => s + f.added, 0), deleted: shown.reduce((s, f) => s + f.deleted, 0), tests: this.#files.filter((f) => isTest(f.path)).length, anyOpen: shown.some((f) => f.open), ...change }; for (const listener of [...this.#listeners]) queueMicrotask(listener); }
  async run() { while (!this.#over) { await this.#load(); await new Promise<void>((done) => (this.#kick = done)); } }
  async #load() {
    const input = this.#input; const first = this.#state.phase === "loading";
    if (!first) this.#post({ refreshing: true });
    await wait(5);
    if (this.#over) return;
    if (input.base === "fix/upload-timeout") return this.#post({ phase: "failed", message: "fatal: bad revision 'fix/upload-timeout'", refreshing: false });
    let list: InventedFile[]; let base: string | null = null, head: string | null = null, title: string | null = null;
    if (input.kind === "branch") { list = invented.scopes.branch; base = input.base ?? "main"; head = invented.branch; }
    else if (input.kind === "workingTree") list = invented.scopes.workingTree;
    else if (input.kind === "commit") { const commit = invented.commits.find((c) => c.sha.startsWith(input.commit ?? "-")); if (!commit) return this.#post({ phase: "failed", message: "Unknown commit " + input.commit, refreshing: false }); list = commit.files; title = commit.subject; }
    else if (input.kind === "turn") { const turn = invented.turns.find((t) => t.number === input.turn); if (!turn) return this.#post({ phase: "failed", message: "Checkpoint unavailable for thread t turn " + input.turn + ": Checkpoint ref is unavailable for turn " + input.turn + ".", refreshing: false }); list = turn.diff.split(/^(?=diff --git )/m).filter(Boolean).map((patch) => { const m = /^diff --git a\/(.+) b\/(.+)$/m.exec(patch)!; const lines = parse(patch); return { path: m[2]!, previousPath: m[1] === m[2] ? null : m[1]!, changeType: /^new file/m.test(patch) ? "new" : /^deleted file/m.test(patch) ? "deleted" : m[1] === m[2] ? "change" : "rename-changed", additions: lines.filter((l) => l.c === "+").length, deletions: lines.filter((l) => l.c === "-").length, patch }; }); }
    else list = [{ ...invented.scopes.branch.find((f) => f.path === "src/queue/worker.ts")! }];
    if (input.base === "feature/health-check" || !input.folder.endsWith("refactor-queue")) list = [];
    if (input.folder.endsWith("paper-lantern")) list = big(500);
    const old = new Map(this.#files.map((f) => [f.path, f]));
    this.#files = [...list].sort((a, b) => order(a.path, b.path)).map((f) => { const was = old.get(f.path); const lines = parse(f.patch); return { path: f.path, previous: f.previousPath, status: status(f.changeType), added: f.additions, deleted: f.deletions, lines, changes: lines, all: null, open: was?.open ?? (input.kind === "toolCall" || input.open), asked: was?.asked ?? false, failure: input.kind === "workingTree" && f.path === "docs/notes.md" && !was ? "Diff no longer available. Refresh the comparison." : null }; });
    this.#show();
    this.#draw({ phase: "ready", refreshing: false, message: null, notice: null, base, head, title, listing: this.#state.listing + 1 });
  }
  #show() { this.cancelFind(); this.#shown = this.#files.filter((f) => !this.#hide || f.asked || !isTest(f.path)); }
  #draw(change: Partial<ComparisonState> = {}) {
    const rows: DiffRow[] = [], hunks: { f: number; before: number }[] = [], out: string[] = []; const can = this.#input.kind !== "turn" && this.#input.kind !== "toolCall";
    this.#shown.forEach((f, i) => {
      out.push("diff --git a/" + (f.previous ?? f.path) + " b/" + f.path); if (f.status === "added") out.push("new file mode 100644"); if (f.status === "deleted") out.push("deleted file mode 100644"); if (f.previous) out.push("similarity index 90%", "rename from " + f.previous, "rename to " + f.path);
      out.push("--- " + (f.status === "added" ? "/dev/null" : "a/" + (f.previous ?? f.path)), "+++ " + (f.status === "deleted" ? "/dev/null" : "b/" + f.path));
      if (!f.open) return;
      if (f.failure || f.lines.length === 0) { rows.push({ file: i, note: f.failure ?? (f.status === "renamed" ? "Renamed without changes" : /\.png$/.test(f.path) ? "Binary file" : "No lines to show"), image: /\.png$/.test(f.path) && f.status !== "deleted" && (this.#input.kind === "branch" || this.#input.kind === "workingTree"), steps: false }); hunks.push({ f: i, before: -1 }); out.push("@@ -0,0 +0,0 @@"); return; }
      let start = 0; const total = f.status === "added" || f.status === "deleted" ? null : (invented.files[f.path]?.text?.split("\n").length ?? 1) - 1;
      for (let k = 1; k <= f.lines.length; k++) {
        const prev = f.lines[k - 1]!, next = f.lines[k]; const po = prev.o + (prev.c !== "+" ? 1 : 0), pn = prev.n + (prev.c !== "-" ? 1 : 0);
        if (next && next.o === po && next.n === pn) continue;
        const part = f.lines.slice(start, k), a = part[0]!; const above = start === 0 ? a.n - 1 : a.n - (f.lines[start - 1]!.n + 1) + (f.lines[start - 1]!.c === "-" ? 1 : 0);
        const lines = Math.max(0, above); rows.push({ file: i, lines, opens: can && lines ? (start === 0 ? "up" : "both") : null, image: false, steps: lines > 100 }); hunks.push({ f: i, before: start });
        const oc = part.filter((l) => l.c !== "+").length, nc = part.filter((l) => l.c !== "-").length; out.push("@@ -" + (oc ? a.o : a.o - 1) + "," + oc + " +" + (nc ? a.n : a.n - 1) + "," + nc + " @@"); for (const l of part) out.push(l.c + l.t); start = k;
        if (!next && can && total !== null && pn <= total) { rows.push({ file: i, lines: total - pn + 1, opens: "down", image: false, steps: total - pn + 1 > 100 }); hunks.push({ f: i, before: f.lines.length }); out.push("@@ -" + (po - 1) + ",0 +" + (pn - 1) + ",0 @@"); }
      }
    });
    this.#rows = rows; this.#hunks = hunks; this.#text = out.length ? out.join("\n") + "\n" : ""; this.#post({ drawing: this.#state.drawing + 1, ...change });
  }
  text() { return this.#text; }
  tree() { const root: PathItem[] = []; const put = (into: PathItem[], parts: string[], at: string, path: string) => { const label = parts[0]!; if (parts.length === 1) { into.push({ id: path, label }); return; } const id = at + label + "/"; let folder = into.find((item) => item.id === id); if (!folder) into.push((folder = { id, label, children: [] })); put(folder.children!, parts.slice(1), id, path); }; for (const f of this.#shown) put(root, f.path.split("/"), "", f.path); const join = (items: PathItem[]): PathItem[] => items.map((item) => { let now = item; while (now.children?.length === 1 && now.children[0]!.children) now = { ...now.children[0]!, label: now.label + "/" + now.children[0]!.label }; return now.children ? { ...now, children: join(now.children) } : now; }); return join(root); }
  header(index: number): DiffHeader | null { const f = this.#shown[index]; return f ? { path: f.path, previous: f.previous, status: f.status, added: f.added, deleted: f.deleted, open: f.open, cut: false, whole: f.all !== null && f.lines.length === f.all.length, expandable: this.#input.kind !== "turn" && this.#input.kind !== "toolCall" && f.status !== "added" && f.status !== "deleted" && f.changes.length > 0, failure: f.failure } : null; }
  indexOf(path: string) { const at = this.#shown.findIndex((f) => f.path === path); return at < 0 ? null : at; }
  row(index: number) { return this.#rows[index] ?? null; }
  setOpen(index: number, open: boolean) { const f = this.#shown[index]; if (f && f.open !== open) { f.open = open; this.#draw(); } }
  setAllOpen(open: boolean) { for (const f of this.#shown) f.open = open; this.#draw(); }
  setHideTests(hide: boolean) { this.#hide = hide; for (const f of this.#files) f.asked = false; this.#show(); this.#draw({ listing: this.#state.listing + 1 }); }
  watch(on: boolean) { if (!on) this.cancelFind(); }
  setNear(_index: number) {}
  reveal(path: string) { const f = this.#files.find((x) => x.path === path); if (!f) return null; if (!this.#shown.includes(f)) { f.asked = true; this.#show(); } f.open = true; this.#draw({ listing: this.#state.listing + 1 }); return this.indexOf(path); }
  retry(index: number) { const f = this.#shown[index]; if (f) { f.failure = null; this.#draw(); } }
  refresh() { this.#kick(); }
  #whole(f: F) { if (f.all) return f.all; const text = invented.files[f.path]?.text?.split("\n").slice(0, -1) ?? []; const all: Line[] = []; let o = 1, n = 1; for (const line of f.changes) { while (n < line.n) all.push({ c: " ", o: o++, n, t: text[n++ - 1] ?? "" }); all.push(line); o = line.o + (line.c !== "+" ? 1 : 0); n = line.n + (line.c !== "-" ? 1 : 0); } while (n <= text.length) all.push({ c: " ", o: o++, n, t: text[n++ - 1]! }); return (f.all = all); }
  async openGap(row: number, open: GapOpen) { await wait(5); const at = this.#hunks[row]; if (!at) return; const f = this.#shown[at.f]!; const all = this.#whole(f), key = (l: Line) => l.c + l.o + ":" + l.n; const have = new Set(f.lines.map(key)); const next = f.lines[at.before], prev = f.lines[at.before - 1]; const gap = all.filter((l) => !have.has(key(l)) && (!next || l.n < next.n + (next.c === "-" ? 1 : 0)) && (!prev || l.n > prev.n - (prev.c === "-" ? 1 : 0))); const show = open === "all" ? gap : open === "down" ? gap.slice(0, 100) : gap.slice(-100); for (const l of show) have.add(key(l)); f.lines = all.filter((l) => have.has(key(l))); this.#draw(); }
  async showWhole(index: number, whole: boolean) { await wait(5); const f = this.#shown[index]; if (!f) return; f.lines = whole ? this.#whole(f) : f.changes; f.open = true; this.#draw(); }
  #on(l: Line, side: Side) { return side === "old" ? l.c !== "+" : l.c !== "-"; }
  #at(side: Side, line: number) { let left = line; for (const f of this.#shown) { if (!f.open || f.failure) continue; const on = f.lines.filter((l) => this.#on(l, side)); if (left < on.length) return { f, line: on[left]! }; left -= on.length; } return null; }
  #view(f: F, side: Side, line: Line) { let above = 0; for (const g of this.#shown) { if (g === f) break; if (g.open && !g.failure) above += g.lines.filter((l) => this.#on(l, side)).length; } return above + f.lines.filter((l) => this.#on(l, side)).indexOf(line); }
  #quote(f: F, first: number, last: number): Quote { const part = f.lines.slice(first, last + 1), end = part[part.length - 1]!, side: Side = part.every((l) => l.c === "-") ? "old" : "new"; const num = (l: Line) => (side === "old" ? l.o : l.n); const sign = part.every((l) => l.c === "+") ? "+" : side === "old" ? "-" : ""; const label = part.length === 1 ? sign + num(part[0]!) : sign + num(part[0]!) + " to " + sign + num(end); const name = f.path.split("/").pop()!; const on = end.c === "-" ? "old" : "new"; return { path: f.path, first, last, side: on, line: f.open ? this.#view(f, on, end) : -1, label, chip: name + " L" + num(part[0]!) + (part.length > 1 ? " to L" + num(end) : "") + (side === "old" ? " (before)" : ""), diff: "@@ -" + part[0]!.o + "," + part.filter((l) => l.c !== "+").length + " +" + part[0]!.n + "," + part.filter((l) => l.c !== "-").length + " @@\n" + part.map((l) => l.c + l.t).join("\n") }; }
  quote(side: Side, start: number, end: number) { const a = this.#at(side, start), b = this.#at(side, end); if (!a || !b || a.f !== b.f) return null; return this.#quote(a.f, a.f.lines.indexOf(a.line), b.f.lines.indexOf(b.line)); }
  relocate(path: string, diff: string, first: number, last: number) { const f = this.#shown.find((x) => x.path === path); if (!f) return null; const want = diff.split("\n").filter((l) => !l.startsWith("@@")); const same = (at: number) => at >= 0 && want.every((l, i) => f.lines[at + i] && f.lines[at + i]!.c + f.lines[at + i]!.t === l); if (same(first)) return this.#quote(f, first, last); for (let d = 1; d < f.lines.length; d++) for (const at of [first - d, first + d]) if (same(at)) return this.#quote(f, at, at + want.length - 1); return null; }
  async find(text: string, matchCase: boolean, word: boolean, regex: boolean): Promise<Found> {
    this.cancelFind();
    if (!text) return { hits: 0, more: false };
    let re: RegExp;
    try {
      const body = regex ? text : text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      re = new RegExp(word ? "\\b(?:" + body + ")\\b" : body, matchCase ? "gu" : "giu");
    } catch {
      return { hits: 0, more: false, failure: "Invalid regular expression" };
    }
    for (const [file, f] of this.#shown.entries()) {
      const bySide: Record<Side, DiffHit[]> = { old: [], new: [] };
      this.#sides.set(f.path, bySide);
      for (const l of f.lines) for (const m of l.t.matchAll(re)) {
        if (!m[0]) continue;
        if (this.#hits.length === 100_000) return { hits: this.#hits.length, more: true };
        const hit: DiffHit = { index: this.#hits.length, file, path: f.path, side: l.c === "-" ? "old" : "new", primary: true, line: l.c === "-" ? l.o : l.n, start: m.index, end: m.index + m[0].length };
        this.#hits.push(hit);
        bySide[hit.side].push(hit);
        if (l.c === " ") bySide.old.push({ ...hit, side: "old", primary: false, line: l.o });
      }
    }
    return { hits: this.#hits.length, more: false };
  }
  cancelFind() { this.#hits = []; this.#sides.clear(); }
  hit(index: number): DiffHit | null { return this.#hits[index] ?? null; }
  hitsIn(old: DiffLines[], fresh: DiffLines[]) {
    const matches = new Set<DiffHit>();
    for (const [side, runs] of [["old", old], ["new", fresh]] as const) {
      for (const { path, start, end } of runs) {
        const hits = path && this.#sides.get(path)?.[side];
        if (!hits) continue;
        let lo = 0, hi = hits.length;
        while (lo < hi) {
          const mid = (lo + hi) >>> 1;
          if (hits[mid]!.line <= start) lo = mid + 1;
          else hi = mid;
        }
        for (let at = lo; at < hits.length && hits[at]!.line <= end + 1; at++) matches.add(hits[at]!);
      }
    }
    return [...matches].sort((a, b) => a.index - b.index);
  }
  passed(path: string, side: Side, line: number) { const at = this.indexOf(path); if (at === null) return null; const first = this.#shown[at]!.lines.find((l) => this.#on(l, side)); return first && (side === "old" ? first.o : first.n) - 1 < line ? at : null; }
  dispose() { this.#over = true; this.#kick(); this.#listeners.clear(); }
}
export const Diffs = {
  async commits(_server: string, _folder: string, _base: string | null): Promise<CommitList> { await wait(5); return { commits: invented.commits.map((c) => ({ sha: c.sha, subject: c.subject, at: Date.parse(c.committedAt) })), more: false }; },
  async refs(_server: string, _folder: string, query: string): Promise<RefRow[]> { await wait(5); const has = (n: string) => n.toLowerCase().includes(query.trim().toLowerCase()); const remote = invented.refs.filter((r) => r.remote); return [...invented.refs.filter((r) => !r.remote && r.name !== invented.branch && has(r.name)).map((r) => ({ name: r.name, remote: remote.find((x) => x.name === "origin/" + r.name)?.name ?? null, remoteOnly: false })), ...remote.filter((r) => has(r.name) && !invented.refs.some((x) => !x.remote && "origin/" + x.name === r.name)).map((r) => ({ name: r.name, remote: null, remoteOnly: true }))]; },
};
export interface ChatFolderState { path?: string | null; repository?: boolean | null; branch?: string | null; local: boolean; windows: boolean; ready: boolean; turns: TurnRow[] }
export class ChatFolder {
  #listeners = new Set<() => void>();
  constructor(readonly server: string, readonly thread: string | null, readonly project: string | null) {}
  now(): ChatFolderState {
    const none = { local: true, windows: true, ready: true, turns: [] };
    if (this.thread && !this.project) return { ...none, path: "C:/work/scratch", repository: false, branch: null };
    if (this.project === "orchard") return { ...none, path: "C:/work/orchard", repository: true, branch: "main" };
    if (this.project === "lantern") return { ...none, path: "C:/work/paper-lantern", repository: true, branch: "main" };
    if (this.thread !== "queue") return { ...none, path: "C:/work/harbor-api", repository: true, branch: "main" };
    return { ...none, path: invented.cwd, repository: true, branch: invented.branch, turns: [...invented.turns].reverse().map((t) => ({ number: t.number, at: Date.parse(t.at), files: t.diff.split("diff --git ").length - 1, lines: t.diff.split("\n").filter((line) => /^[+-]/.test(line)).length })) };
  }
  onChange(listener: () => void) { this.#listeners.add(listener); return () => void this.#listeners.delete(listener); }
  dispose() { this.#listeners.clear(); }
}
