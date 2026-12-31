// Workflow drafts belong to this device. A queued save belongs to the exact server
// and file that were open when the user requested it, even after a restart.
import { cleanup, effect, signal, untracked } from "nsh";
import { deferPart, loadPart, readPart, writePart } from "../../shell/api";
import { dismissToast, toast } from "../../ui";
import { workflows } from "./data";
import { draftOf, newFile, type Draft, type SavedDraft } from "./draft";

const KEY = "vanish.workflow-drafts";
interface Edit { server: string; name: string; draft: Draft }
const held = signal<ReadonlyMap<string, Edit>>(new Map());
let visible: Draft | null = null;
const at = (server: string, name: string) => JSON.stringify([server, name]);
const notice = (server: string, name: string) => "workflow-save/" + at(server, name);

function snapshot() {
  const all = [...untracked(held).values()];
  return all.length ? JSON.stringify(all.map(({ server, name, draft }) => ({ server, name, ...draft.snapshot() }))) : null;
}

function keep(edit: Edit, save: boolean, when: "now" | "later" = "now") {
  const key = at(edit.server, edit.name);
  const before = untracked(held);
  if (!save && !before.has(key)) return;
  if (save !== before.has(key)) {
    const next = new Map(before);
    if (save) next.set(key, edit);
    else next.delete(key);
    held.set(next);
  }
  if (when === "later") deferPart(KEY, snapshot);
  else void writePart(KEY, snapshot);
}

function make(server: string, name: string, saved: SavedDraft): Edit {
  const draft: Draft = draftOf(saved.base, saved.text, (when) => keep(edit, untracked(draft.dirty) || untracked(draft.saving), when), saved.queued);
  const edit = { server, name, draft };
  return edit;
}

loadPart(KEY, (stored) => {
  if (!stored) return;
  const rows: unknown = JSON.parse(stored);
  if (!Array.isArray(rows)) throw new Error("Unreadable workflow drafts");
  const edits = new Map<string, Edit>();
  for (const row of rows) {
    if (!row || typeof row.server !== "string" || typeof row.name !== "string" || typeof row.text !== "string" ||
        (row.base !== null && typeof row.base !== "string") || typeof row.queued !== "boolean") {
      throw new Error("Unreadable workflow draft");
    }
    edits.set(at(row.server, row.name), make(row.server, row.name, row));
  }
  held.set(edits);
});

export const readEdits = () => readPart(KEY);
export const heldNames = (server: string) => [...held().values()].filter((edit) => edit.server === server).map((edit) => edit.name);

export function editFile(server: string, name: string, source: string | null) {
  const existing = untracked(held).get(at(server, name));
  const edit = existing ?? make(server, name, { base: source, text: source ?? newFile(name), queued: false });
  if (!existing && source === null) keep(edit, true);
  // The editor shows the problem. A persistent notice here covers Review.
  dismissToast(notice(server, name));
  visible = edit.draft;
  cleanup(() => {
    if (visible === edit.draft) visible = null;
  });
  return edit.draft;
}

export function forgetFile(server: string, name: string) {
  const edit = untracked(held).get(at(server, name));
  if (edit) keep(edit, false);
}

export const saveFile = (server: string, name: string, draft: Draft) =>
  draft.save((text, expected) => workflows.saveFile(server, name, text, expected));

export function useWorkflowSaves() {
  effect(() => {
    for (const { server, name, draft } of held().values()) {
      if (!draft.queued() || !workflows.connected(server)) continue;
      untracked(() => void saveFile(server, name, draft).then(() => {
        if (draft === visible) return;
        const why = draft.failure() ?? draft.problems()[0]?.message;
        if (why) toast({ id: notice(server, name), type: "error", title: `Could not save ${name}`, description: why });
      }));
    }
  });
}
