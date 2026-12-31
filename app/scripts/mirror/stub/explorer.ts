// Stand-in of src/files/: the tree, open files, search and editors of the invented projects.
// What goes wrong is chosen by content: a text with "CONFLICT" finds the file changed on disk, one with
// "DISK FULL" cannot be written, "HOLD SAVE" waits for a reply, "docs/locked.md" is read-only.
import { host, Storage } from "nsh";
import { invented } from "./invented";
import type { PathItem } from "./files";

export interface TreeState { loading: boolean; busy: boolean; problem?: string | null; searching: boolean; truncated: boolean; someClosed: boolean; folders: boolean; empty: boolean; listing: number }
interface TreeRow { folder: boolean; ignored: boolean; loading: boolean; changed: boolean; failure?: string | null }
type FileKind = "text" | "markdown" | "table" | "notebook" | "html" | "diagram" | "image" | "video" | "audio" | "archive" | "database" | "font" | "other";
type FilePhase = "loading" | "text" | "image" | "folder" | "none" | "failed";
export interface FileState { phase: FilePhase; kind: FileKind; bytes: number; lines: number; message?: string | null; generation: number; partial: boolean; offered: boolean; editable: boolean; readOnly: boolean; unsaved: boolean; saving: boolean; conflict: boolean; problem?: string | null; url?: string | null; table?: TableSize | null; notebook?: NotebookSize | null }
interface NotebookSize { language: string; cells: number }
type NotebookCellKind = "markdown" | "code" | "raw";
export interface NotebookOutput { text?: string | null; image?: string | null }
export interface NotebookCell { kind: NotebookCellKind; source: string; outputs: NotebookOutput[] }
interface TableSize { columns: string[]; rows: number; cut: boolean }
export interface FoundPath { path: string; ignored: boolean; hits: number[] }
interface FoundPaths { entries: FoundPath[]; more: boolean }
interface HitRange { start: number; end: number }
interface TextHit { path: string; line: number; column: number; text: string; ranges: HitRange[] }
export interface TextFound { hits: TextHit[]; files: number; more: boolean; failure?: string | null }
interface Located { path: string; folder: boolean }
export interface EditorChoice { id: string; name: string }
interface TextQuote { text: string; language: string }
interface LineSpan { first: number; last: number }
export interface FolderEntry { path: string; name: string; folder: boolean; ignored: boolean }
interface FolderList { entries: FolderEntry[]; more: boolean }

const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
type Content = { text?: string; base64?: string; bytes?: number };
const harbor = (): Record<string, Content> => ({
  ...invented.files,
  "assets/broken.ttf": { bytes: 120 },
  "assets/harbor.bin": { bytes: 48_213 },
  "assets/harbor.ttf": { bytes: 206_000 },
  "assets/horn.wav": { bytes: 88_244 },
  "assets/private.zip": { bytes: 277 },
  "assets/release.zip": { bytes: 4_961 },
  "assets/tour.mp4": { bytes: 2_400_000 },
  "data/harbor.sqlite": { bytes: 12_288 },
  "data/events.log": { text: Array.from({ length: 30_000 }, (_, n) => "2026-12-24T10:" + String(n % 60).padStart(2, "0") + ":00Z info job " + n + " taken by worker " + (n % 4) + ", kind mail, attempt 1").join("\n") + "\n" },
  "data/tides.csv": { text: "day,low,high,station\n" + Array.from({ length: 5000 }, (_, n) => n + "," + (n % 12) + ":" + String((n * 7) % 60).padStart(2, "0") + "," + ((n + 6) % 12) + ":" + String((n * 11) % 60).padStart(2, "0") + ",station " + (n % 9)).join("\n") + "\n" },
  "docs/arrival.mmd": { text: "flowchart LR\n  Ship --> Berth\n  Berth --> Unload\n" },
  "docs/broken.mmd": { text: "flowchart LR\n  Ship[Never closed --> Berth\n" },
  "data/tides.ipynb": { text: JSON.stringify({ nbformat: 4, metadata: { language_info: { name: "python" } }, cells: [{ cell_type: "markdown", source: ["# Tides\n", "The water by **hour**."] }, { cell_type: "code", source: ["levels = [1.2, 3.4]\n", "print(max(levels))"], outputs: [{ output_type: "stream", name: "stdout", text: ["3.4\n"] }, { output_type: "display_data", data: { "image/png": invented.files["assets/logo.png"]?.base64 } }] }, { cell_type: "raw", source: "kept as it is" }] }, null, 1) + "\n" },
  "docs/locked.md": { text: "# Locked\n\nThis file may only be read.\n" },
});
const lantern = () => { const all: Record<string, Content> = {}; for (let n = 0; n < 3000; n++) all["src/area" + (n % 60) + "/part" + (n % 7) + "/file" + n + ".ts"] = { text: "export const value" + n + " = " + n + ";\n" }; all["README.md"] = { text: "# paper-lantern\n" }; return all; };
const disks = new Map<string, Record<string, Content>>();
const disk = (folder: string) => { let found = disks.get(folder); if (!found) disks.set(folder, (found = folder.endsWith("paper-lantern") ? lantern() : folder.endsWith("orchard") ? { "README.md": { text: "# orchard\n" }, "seed/orchards.sql": { text: "insert into orchards values (1);\n" }, "src/seed.ts": { text: "export const seed = 1;\n" } } : harbor())); return found; };
const ignoredIn = (path: string) => invented.ignored.some((entry) => path === entry || path === entry.replace(/\/$/, "") || entry.startsWith(path + "/") || path.startsWith(entry.replace(/\/?$/, "/")));
const changedIn = (folder: string) => (folder.endsWith("refactor-queue") ? invented.scopes.workingTree.map((file) => file.path) : []);
const natural = (a: string, b: string) => a.toLowerCase().localeCompare(b.toLowerCase(), undefined, { numeric: true });
const kinds: [RegExp, FileKind][] = [[/\.(md|mdx|markdown|mdown|mkd)$/i, "markdown"], [/\.(csv|tsv)$/i, "table"], [/\.ipynb$/i, "notebook"], [/\.html?$/i, "html"], [/\.(mmd|mermaid)$/i, "diagram"], [/\.(apng|avif|bmp|gif|ico|jfif|jpe?g|png|svg|tiff?|webp)$/i, "image"], [/\.(mp4|webm|mov|mkv|avi|m4v|ogv)$/i, "video"], [/\.(mp3|wav|og[ga]|flac|aac|m4a|opus|aiff|weba)$/i, "audio"], [/\.(zip|jar|tar|gz|tgz)$/i, "archive"], [/\.(sqlite3?|db)$/i, "database"], [/\.(ttf|otf|woff2?)$/i, "font"]];
const kindOf = (path: string): FileKind => kinds.find(([ending]) => ending.test(path))?.[1] ?? "text";
const childrenOf = (files: Record<string, Content>, folder: string) => { const folders = new Set<string>(), leaves: string[] = []; for (const path of Object.keys(files)) { if (!path.startsWith(folder)) continue; const rest = path.slice(folder.length), slash = rest.indexOf("/"); if (slash < 0) leaves.push(path); else folders.add(folder + rest.slice(0, slash)); } return { folders: [...folders].sort(natural), leaves: leaves.sort(natural) }; };

export class Explorer {
  #folder: string; #open: Set<string>; #read = new Set<string>(); #loading = true; #query = ""; #found: string[] | null = null; #closed = new Set<string>(); #listeners = new Set<() => void>(); #listing = 0; #over = false; #busy = false;
  constructor(readonly server: string, folder: string, open: readonly string[]) { this.#folder = folder; this.#open = new Set(open); }
  state(): TreeState { const all = this.#folders(); return { loading: this.#loading, busy: this.#busy, problem: null, searching: this.#query !== "" && this.#found === null, truncated: false, someClosed: all.some((path) => !this.#on(path) && !ignoredIn(path)), folders: all.length > 0, empty: this.items().length === 0, listing: this.#listing }; }
  #folders() { const all = new Set<string>(); for (const path of this.#found ?? Object.keys(disk(this.#folder))) { const parts = path.split("/"); for (let n = 1; n < parts.length; n++) all.add(parts.slice(0, n).join("/")); } return [...all]; }
  #on(path: string) { return this.#found ? !this.#closed.has(path) : this.#open.has(path); }
  onChange(listener: () => void) { this.#listeners.add(listener); return () => void this.#listeners.delete(listener); }
  #post() { this.#listing++; for (const listener of [...this.#listeners]) queueMicrotask(listener); }
  async run() { await wait(5); this.#loading = false; for (const path of this.#open) this.#read.add(path); if (!this.#over) this.#post(); }
  items(): PathItem[] {
    if (this.#loading) return [];
    const files = disk(this.#folder), found = this.#found && new Set(this.#found);
    const list = (folder: string): PathItem[] => { const { folders, leaves } = childrenOf(files, folder); return [...folders.filter((path) => !found || this.#found!.some((hit) => hit.startsWith(path + "/"))).map((path) => { let last = path, label = path.slice(folder.length); if (this.#on(path) || found) for (;;) { const inner = childrenOf(files, last + "/"); if (inner.leaves.length || inner.folders.length !== 1) break; label += inner.folders[0]!.slice(last.length); last = inner.folders[0]!; } return { id: last, label, expandable: true, children: this.#on(last) ? list(last + "/") : [] }; }), ...leaves.filter((path) => !found || found.has(path)).map((path) => ({ id: path, label: path.slice(folder.length) }))]; };
    return list("");
  }
  openRows() { return this.#folders().filter((path) => this.#on(path)); }
  openFolders() { return [...this.#open]; }
  row(path: string): TreeRow { const files = disk(this.#folder), folder = !(path in files), changed = changedIn(this.#folder); return { folder, ignored: ignoredIn(path), loading: folder && this.#open.has(path) && !this.#read.has(path), changed: folder ? changed.some((file) => file.startsWith(path + "/")) : changed.includes(path), failure: null }; }
  rowOf(path: string) { let last = path; while (!(last in disk(this.#folder))) { const inner = childrenOf(disk(this.#folder), last + "/"); if (inner.leaves.length || inner.folders.length !== 1) break; last = inner.folders[0]!; } return last; }
  setOpen(path: string, open: boolean) { if (this.#found) { if (open) this.#closed.delete(path); else this.#closed.add(path); return this.#post(); } if (open) { let last = path; this.#open.add(last); for (;;) { const inner = childrenOf(disk(this.#folder), last + "/"); if (inner.leaves.length || inner.folders.length !== 1) break; last = inner.folders[0]!; this.#open.add(last); } void wait(5).then(() => { this.#read.add(path); this.#read.add(last); this.#post(); }); } else { const parts = path.split("/"); this.#open.delete(path); for (let n = parts.length - 1; n > 0; n--) { const above = parts.slice(0, n).join("/"), inner = childrenOf(disk(this.#folder), above + "/"); if (inner.leaves.length || inner.folders.length !== 1) break; this.#open.delete(above); } } this.#post(); }
  openAll() { for (const path of this.#folders()) if (!ignoredIn(path)) { this.#open.add(path); this.#read.add(path); } this.#closed.clear(); this.#post(); }
  closeAll() { if (this.#found) this.#closed = new Set(this.#folders()); else this.#open.clear(); this.#post(); }
  reveal(path: string) { const parts = path.split("/"); let more = false; for (let n = 1; n < parts.length; n++) { const above = parts.slice(0, n).join("/"); if (!this.#open.has(above)) more = true; this.#open.add(above); this.#read.add(above); } if (more) this.#post(); }
  find(text: string) { this.#query = text.trim(); this.#found = null; if (!this.#query) return this.#post(); const asked = this.#query; this.#post(); void wait(5).then(() => { if (asked !== this.#query) return; this.#found = Object.keys(disk(this.#folder)).filter((path) => fuzzy(path, asked) !== null).slice(0, 200); this.#closed.clear(); this.#post(); }); }
  refresh() { this.#busy = true; this.#post(); void wait(5).then(() => { this.#busy = false; this.#post(); }); }
  watch(_on: boolean) {}
  dispose() { this.#over = true; this.#listeners.clear(); }
}

/** The places of the letters of `query` in `path`, the file name first. */
function fuzzy(path: string, query: string): number[] | null {
  const text = path.toLowerCase(), want = query.toLowerCase().replaceAll(" ", ""), name = path.lastIndexOf("/") + 1;
  const whole = text.indexOf(want, name) >= 0 ? text.indexOf(want, name) : text.indexOf(want);
  if (whole >= 0) return Array.from(want, (_, n) => whole + n);
  const hits: number[] = []; let at = 0;
  for (const letter of want) { at = text.indexOf(letter, at); if (at < 0) return null; hits.push(at++); }
  return hits;
}
const cellsOf = (line: string, by: string) => { const cells: string[] = []; let cell = "", quoted = false; for (let n = 0; n < line.length; n++) { const c = line[n]!; if (quoted) { if (c !== '"') cell += c; else if (line[n + 1] === '"') { cell += c; n++; } else quoted = false; } else if (c === '"') quoted = true; else if (c === by) { cells.push(cell); cell = ""; } else cell += c; } return [...cells, cell]; };
const MB = 1_000_000;
const lineCount = (text: string) => text.split("\n").length - (text.endsWith("\n") ? 1 : 0);

const attachment = "12:04:31 queue started, 3 workers\n12:04:33 job 118 failed: connection reset\n12:04:33 job 118 tried again in 2 s\n12:04:36 job 118 done\n";
export class OpenFile {
  #listeners = new Set<() => void>(); #text = ""; #base = ""; #rows: string[] = []; #over = false; #timer: number | null = null; #state: FileState;
  constructor(readonly server: string, readonly folder: string, readonly path: string) { this.#state = { phase: "loading", kind: kindOf(path), bytes: 0, lines: 0, generation: 0, partial: false, offered: false, editable: false, readOnly: false, unsaved: false, saving: false, conflict: false }; }
  state() { return this.#state; }
  text() { return this.#text; }
  onChange(listener: () => void) { this.#listeners.add(listener); return () => void this.#listeners.delete(listener); }
  #post(change: Partial<FileState>) { this.#state = { ...this.#state, ...change }; for (const listener of [...this.#listeners]) queueMicrotask(listener); }
  draft() { return this.#state.unsaved ? { original: this.#base, text: this.#text } : null; }
  recover(draft: { original: string; text: string }) {
    this.#base = draft.original;
    this.#text = draft.text;
    const current = disk(this.folder)[this.path]?.text;
    this.#post({ phase: "text", generation: 1, bytes: this.#base.length, lines: lineCount(this.#text), editable: true, unsaved: current !== this.#text, conflict: current !== this.#text && current !== this.#base });
  }
  async run() {
    await wait(5);
    if (this.#over) return;
    if (this.#state.unsaved) this.save();
    else this.#load();
  }
  #load() {
    const attached = this.folder.startsWith("attachment:"), files = attached ? {} : disk(this.folder), content = attached ? { text: attachment } : files[this.path], generation = this.#state.generation + 1;
    if (!content) return this.#post(Object.keys(files).some((path) => path.startsWith(this.path.replace(/\/$/, "") + "/")) ? { phase: "folder" } : { phase: "failed", message: "'" + this.path + "' does not exist." });
    if (content.base64) return this.#post({ phase: "image", bytes: Math.floor(content.base64.length * 0.75), url: "data:image/png;base64," + content.base64, generation });
    if (content.text === undefined) return this.#post({ phase: "none", kind: ["text", "image"].includes(this.#state.kind) ? "other" : this.#state.kind, bytes: content.bytes ?? 0 });
    const text = content.text, bytes = text.length;
    this.#text = this.#base = text;
    const table = this.#state.kind === "table" ? this.#table(text) : null, notebook = this.#state.kind === "notebook" ? this.#notebook(text) : null;
    this.#post({ phase: "text", bytes, lines: lineCount(text), generation, partial: false, editable: !attached && bytes <= MB && this.path !== "docs/locked.md", readOnly: bytes > MB || this.path === "docs/locked.md", unsaved: false, conflict: false, table, notebook, message: null });
  }
  #cells: NotebookCell[] = [];
  #notebook(text: string): NotebookSize | null { try { const all = JSON.parse(text) as { metadata: { language_info: { name: string } }; cells: { cell_type: NotebookCellKind; source: string | string[]; outputs?: { text?: string[]; data?: Record<string, string> }[] }[] }; this.#cells = all.cells.map((cell) => ({ kind: cell.cell_type, source: [cell.source].flat().join(""), outputs: (cell.outputs ?? []).map((output) => (output.data?.["image/png"] ? { image: "data:image/png;base64," + output.data["image/png"] } : { text: (output.text ?? []).join("") })) })); return { language: all.metadata.language_info.name, cells: this.#cells.length }; } catch { return null; } }
  notebookCell(index: number): NotebookCell | null { return this.#cells[index] ?? null; }
  #table(text: string): TableSize { this.#rows = text.split("\n").filter(Boolean); const by = this.path.endsWith(".tsv") ? "\t" : ","; return { columns: cellsOf(this.#rows[0] ?? "", by), rows: Math.max(0, this.#rows.length - 1), cut: this.#rows.length > 5000 }; }
  cells(row: number) { return cellsOf(this.#rows[row + 1] ?? "", this.path.endsWith(".tsv") ? "\t" : ","); }
  edit(text: string): boolean {
    if (!this.#state.editable) return false;
    if (text === this.#text) return this.#state.unsaved;
    this.#text = text;
    const unsaved = text !== this.#base;
    const lines = lineCount(text);
    if (unsaved !== this.#state.unsaved || lines !== this.#state.lines) {
      this.#post({ unsaved, lines, problem: unsaved ? this.#state.problem : null, conflict: unsaved && this.#state.conflict });
    }
    if (this.#timer !== null) clearTimeout(this.#timer);
    this.#timer = unsaved ? setTimeout(() => this.save(), 500) : null;
    return unsaved;
  }
  save() {
    if (this.#timer !== null) clearTimeout(this.#timer);
    this.#timer = null;
    if (this.#text === this.#base || this.#state.conflict || this.#state.saving) return;
    if (this.#text.includes("CONFLICT")) return this.#post({ conflict: true });
    if (this.#text.includes("DISK FULL")) return this.#post({ problem: "There is not enough space on the disk." });
    if (this.#text.includes("HOLD SAVE")) {
      this.#post({ saving: true });
      host.on("file-saved", () => {
        if (!this.#state.saving) return;
        this.#write();
        this.#post({ saving: false });
      });
      void Storage.setItem("fixture.saving", this.path);
      return;
    }
    this.#write();
  }
  #write() { disk(this.folder)[this.path] = { text: this.#text }; this.#base = this.#text; const table = this.#state.kind === "table" ? this.#table(this.#text) : null, notebook = this.#state.kind === "notebook" ? this.#notebook(this.#text) : null; this.#post({ unsaved: false, conflict: false, problem: null, bytes: this.#text.length, table, notebook }); }
  markdown() { const front = /^---\r?\n[\s\S]*?\r?\n---\r?\n/.exec(this.#text); return front ? this.#text.slice(front[0].length) : this.#text; }
  toggleTask(index: number, checked: boolean) { let at = -1, fenced = false; const lines = this.#text.split("\n").map((line) => { if (/^\s*(```|~~~)/.test(line)) fenced = !fenced; if (fenced || !/^\s*([-*+]|\d+[.)])\s+\[[ xX]\]\s/.test(line)) return line; at++; return at === index ? line.replace(/\[[ xX]\]/, checked ? "[x]" : "[ ]") : line; }); this.edit(lines.join("\n")); this.#post({ generation: this.#state.generation + 1 }); }
  quote(first: number, last: number): TextQuote { return { text: this.#text.split("\n").slice(first, last + 1).join("\n"), language: /\.([a-z0-9]+)$/i.exec(this.path)?.[1]?.toLowerCase() ?? "text" }; }
  relocate(text: string, first: number, last: number): LineSpan | null { const lines = this.#text.split("\n"), want = text.split("\n"), same = (at: number) => at >= 0 && want.every((line, n) => lines[at + n] === line); for (let away = 0; away < lines.length; away++) for (const at of [first - away, first + away]) if (same(at)) return { first: at, last: at + want.length - 1 }; return first < lines.length ? { first, last: Math.min(last, lines.length - 1) } : null; }
  overwrite() { this.#write(); }
  discard() { this.#text = this.#base; this.#post({ unsaved: false, conflict: false, problem: null, lines: lineCount(this.#text), generation: this.#state.generation + 1 }); }
  loadAll() { this.#load(); }
  refresh() { if (!this.#state.unsaved) this.#load(); }
  watch(_on: boolean) {}
  dispose() { this.save(); this.#over = true; this.#listeners.clear(); }
}

const inside = (folder: string, path: string) => { const from = folder.replaceAll("\\", "/").toLowerCase() + "/", full = path.replaceAll("\\", "/"); return full.toLowerCase().startsWith(from) ? full.slice(from.length) : full; };
export const Files = {
  async diagram(source: string): Promise<string> { await wait(5); const names = [...new Set(source.match(/\b[A-Z][a-z]+\b/g))]; if (/\[[^\]]*$/m.test(source)) throw new Error("Parse error on line 2: a node is not closed."); return "data:image/svg+xml;base64," + btoa(`<svg xmlns="http://www.w3.org/2000/svg" width="${names.length * 130}" height="60">${names.map((name, at) => `<rect x="${at * 130 + 1}" y="10" width="100" height="40" rx="6" fill="#161616" stroke="#5c5c5c"/><text x="${at * 130 + 51}" y="35" text-anchor="middle" font-family="Segoe UI" font-size="14" fill="#f5f5f5">${name}</text>`).join("")}</svg>`); },
  async find(_server: string, folder: string, query: string): Promise<FoundPaths> { await wait(5); const all = Object.keys(disk(folder)).flatMap((path) => { const hits = query.trim() ? fuzzy(path, query.trim()) : []; return hits ? [{ path, ignored: ignoredIn(path), hits }] : []; }); return { entries: all.slice(0, 200), more: all.length > 200 }; },
  async findText(_server: string, folder: string, text: string, matchCase: boolean, word: boolean, regex: boolean): Promise<TextFound> { await wait(5); let re: RegExp; try { const body = regex ? text : text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"); re = new RegExp(word ? "\\b(?:" + body + ")\\b" : body, matchCase ? "g" : "gi"); } catch { return { hits: [], files: 0, more: false, failure: "Invalid regular expression" }; } const hits: TextHit[] = []; for (const [path, content] of Object.entries(disk(folder))) { if (ignoredIn(path) || !content.text) continue; content.text.split("\n").forEach((line, n) => { const ranges = [...line.matchAll(re)].filter((m) => m[0]).map((m) => ({ start: m.index, end: m.index + m[0].length })); if (ranges.length && hits.length < 500) hits.push({ path, line: n + 1, column: ranges[0]!.start + 1, text: line, ranges }); }); } return { hits, files: new Set(hits.map((hit) => hit.path)).size, more: hits.length >= 500 }; },
  async locate(_server: string, folder: string, path: string, _thread: string | null): Promise<Located | null> { await wait(5); const files = disk(folder), at = inside(folder, path).replace(/^\.\//, "").replace(/\/$/, ""); if (at in files) return { path: at, folder: false }; if (at === "" || at === "." || Object.keys(files).some((file) => file.startsWith(at + "/"))) return { path: at === "." ? "" : at, folder: true }; const near = Object.keys(files).filter((file) => file.endsWith("/" + at)); return near.length === 1 ? { path: near[0]!, folder: false } : null; },
  async picture(server: string, folder: string, path: string): Promise<string> { return Files.url(server, folder, path); },
  async save(_server: string, _folder: string, _path: string, _target: string) { await wait(5); },
  async copy(path: string) { await wait(5); if (!/^[A-Z]:/.test(path)) throw new Error(`There is no file at this path any more: ${path}`); },
  async list(_server: string, folder: string, path: string): Promise<FolderList> { await wait(5); if (path === "deploy") throw new Error("The folder could not be read."); const { folders, leaves } = childrenOf(disk(folder), path ? path + "/" : ""); return { entries: [...folders.map((at) => ({ path: at, name: at.split("/").pop()!, folder: true, ignored: ignoredIn(at) })), ...leaves.map((at) => ({ path: at, name: at.split("/").pop()!, folder: false, ignored: ignoredIn(at) }))], more: false }; },
  async url(_server: string, folder: string, path: string): Promise<string> { await wait(5); if (path === "assets/harbor.ttf") return "asset:/assets/fonts/Inter-Bold.ttf"; if (path === "assets/horn.wav") return "file:///C:/Windows/Media/Alarm01.wav"; const content = disk(folder)[path]; if (!content?.base64) throw new Error("The file could not be loaded."); return "data:image/png;base64," + content.base64; },
};
export const Editors = {
  async list(_server: string): Promise<EditorChoice[]> { await wait(5); return [{ id: "vscode", name: "VS Code" }, { id: "zed", name: "Zed" }, { id: "file-manager", name: "File Explorer" }]; },
  async open(_server: string, _path: string, editor: string, _isFile: boolean, _line: number | null, _column: number | null): Promise<string | null> { await wait(5); if (editor === "zed") throw new Error("Zed could not be started."); return null; },
  async reveal(_server: string, _path: string) { await wait(5); },
};

type ArchivePhase = "ready" | "locked" | "failed";
export interface ArchiveInfo { phase: ArchivePhase; message?: string | null; files: number; bytes: number }
export interface ArchiveRow { name: string; path: string; folder: boolean; bytes: number; changed?: string | null }
export interface ArchiveEntry { text?: string | null; image?: string | null; cut: boolean }
const packed: Record<string, Content> = { "docs/setup.md": { text: "# Setup\n\nCopy the folder and run `harbor start`.\n" }, "docs/logo.png": invented.files["assets/logo.png"] ?? { bytes: 1 }, "harbor.exe": { bytes: 4_120 }, "notes.txt": { text: "Harbor 1.4\n\n- Tides are read every ten minutes.\n- Moorings show who is late.\n" } };
export class ArchiveFile {
  constructor(readonly server: string, readonly folder: string, readonly path: string) {}
  async open(password: string | null): Promise<ArchiveInfo> { await wait(5); if (this.path.endsWith("private.zip") && password !== "harbor") return { phase: "locked", message: password === null ? "This file requires a password." : "Incorrect password. Try again.", files: 0, bytes: 277 }; if (!(this.path in disk(this.folder))) return { phase: "failed", message: "This is not a readable ZIP archive.", files: 0, bytes: 0 }; return { phase: "ready", files: this.path.endsWith("private.zip") ? 1 : Object.keys(packed).length, bytes: disk(this.folder)[this.path]!.bytes ?? 0 }; }
  list(folder: string): ArchiveRow[] { const all = this.path.endsWith("private.zip") ? { "notes.txt": packed["notes.txt"]! } : packed, { folders, leaves } = childrenOf(all, folder ? folder + "/" : ""); const name = (path: string) => path.split("/").pop()!, size = (path: string) => packed[path]!.bytes ?? packed[path]!.text?.length ?? 320; return [...folders.map((path) => ({ name: name(path), path, folder: true, bytes: Object.keys(all).filter((file) => file.startsWith(path + "/")).reduce((sum, file) => sum + size(file), 0), changed: null })), ...leaves.map((path) => ({ name: name(path), path, folder: false, bytes: size(path), changed: "2026-12-20" }))]; }
  async show(path: string): Promise<ArchiveEntry> { await wait(5); const { text, base64 } = packed[path] ?? {}; if (base64) return { image: "data:image/png;base64," + base64, cut: false }; if (text === undefined) throw new Error("Only UTF-8 text and images can be opened inside an archive."); return { text, cut: false }; }
  dispose() {}
}
interface DatabaseTable { name: string; rows: number }
export interface DatabaseInfo { tables: DatabaseTable[]; bytes: number; page: number }
interface DatabaseCell { text: string; note: boolean }
export interface DatabasePage { columns: string[]; rows: DatabaseCell[][] }
export class DatabaseFile {
  constructor(readonly server: string, readonly folder: string, readonly path: string) {}
  async open(): Promise<DatabaseInfo> { await wait(5); return { tables: [{ name: "berths", rows: 120 }, { name: "visits", rows: 0 }], bytes: 12_288, page: 50 }; }
  async page(table: string, page: number): Promise<DatabasePage> { await wait(5); const cell = (text: string, note = false) => ({ text, note }); if (table === "visits") return { columns: ["id", "ship"], rows: [] }; return { columns: ["id", "name", "ship", "plan"], rows: Array.from({ length: Math.min(50, 120 - page * 50) }, (_, n) => { const id = page * 50 + n + 1; return [cell(String(id)), cell("Berth " + id), id % 4 === 0 ? cell("NULL", true) : cell("ship " + (id * 7) % 30), cell("[blob: " + (8 + (id % 5)) + " bytes]", true)]; }) }; }
  dispose() {}
}
