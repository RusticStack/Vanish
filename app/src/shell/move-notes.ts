import { computed, signal, untracked } from "nsh";
import type { ChatRef } from "./client";
import { confirm } from "./dialogs";
import { draftValues, writePart } from "./draft-storage";

// Keep existing drafts under their original keys, including edits to an agent proposal.
const NOTES = "vanish.move-note.";
const notes = draftValues<{ text: string | null } | null>(NOTES, null, (_, cell, stored) => {
  if (!untracked(cell)) cell.set({ text: stored });
});

// A schedule or departure receipt does not prove that the provider accepted a note.
// Keep submitted versions available in either picker until explicitly discarded.
type Version = { id: string; text: string };
type Versions = { next: number; entries: Version[] };
const SAVED = "vanish.move-notes.";
const keyOf = (chat: ChatRef) => JSON.stringify([chat.server, chat.thread]);
const saved = draftValues<Versions>(SAVED, { next: 1, entries: [] }, (_, cell, stored) => {
  const value: Versions = JSON.parse(stored);
  if (!Number.isSafeInteger(value?.next) || !Array.isArray(value.entries)
      || !value.entries.every((entry) => typeof entry?.id === "string" && typeof entry.text === "string")) {
    throw new Error("Could not read the saved continuation notes.");
  }
  cell.set(value);
});

function store(key: string, value: Versions) {
  const cell = saved.entry(key);
  cell.set(value);
  return writePart(SAVED + key, () => JSON.stringify(untracked(cell)));
}

async function keep(key: string, ...texts: string[]) {
  const submitted = new Set(texts.filter((text) => text.length > 0));
  if (!submitted.size) return true;
  const versions = untracked(saved.entry(key));
  let next = versions.next;
  // A retry gets a new id so a confirmation still open for the older version
  // cannot delete it. Keep only one copy of identical text.
  const added = [...submitted].map((text) => ({ id: String(next++), text }));
  const earlier = versions.entries.filter((entry) => !submitted.has(entry.text));
  return store(key, { next, entries: added.concat(earlier) });
}

/** When the source becomes read-only, keep its notes available in the next picker. */
export async function takeMoveNotes(from: ChatRef, to: ChatRef) {
  const source = keyOf(from);
  const target = keyOf(to);
  if (source === target) return;
  const [before, draft] = await Promise.all([saved.loaded(source), notes.loaded(source)]);
  if (!before.entries.length && !draft?.text) return;
  await saved.loaded(target);
  if (!await keep(target, draft?.text ?? "", ...before.entries.map((entry) => entry.text))) {
    throw new Error("Could not save the continuation notes on this device.");
  }
  // Only release copies known to be saved under the new key. A later edit may
  // have returned to the exact same text in the meantime.
  const cell = notes.entry(source);
  if (draft && untracked(cell) === draft) {
    cell.set(null);
    void writePart(NOTES + source, () => untracked(cell)?.text || null);
  }
  if (untracked(saved.entry(source)) === before) void store(source, { ...before, entries: [] });
}

export function moveNotes(chat: ChatRef, request: string | undefined, proposed: () => string) {
  const key = keyOf(chat);
  const draft = request === undefined ? key : JSON.stringify([chat.server, chat.thread, request]);
  const note = computed(() => notes.read(draft)?.text ?? proposed());
  const loaded = signal(false);
  const failed = signal(false);
  const load = () => {
    failed.set(false);
    void Promise.all([notes.loaded(draft), saved.loaded(key)]).then(() => loaded.set(true), () => failed.set(true));
  };
  load();
  const edit = (text: string | null) => {
    const cell = notes.entry(draft);
    cell.set({ text });
    void writePart(NOTES + draft, () => untracked(cell)?.text || null);
  };
  const versions = computed(() => saved.read(key).entries);
  const picked = signal<string | null>(null);
  const selected = computed(() => versions().find((entry) => entry.id === picked()) ?? versions()[0]);
  const restore = async () => {
    const entry = selected();
    if (!entry || entry.text === note()) return;
    const before = untracked(notes.entry(draft));
    const current = note();
    if (!await keep(key, current)) return;
    if (before === untracked(notes.entry(draft)) && current === note() && versions().includes(entry)) edit(entry.text);
  };
  const discard = async () => {
    const entry = selected();
    if (!entry || !await confirm({
      title: "Discard this saved note?",
      description: "The text in the editor will stay as it is.",
      destructive: true,
      confirmLabel: "Discard note",
    })) return;
    const current = untracked(saved.entry(key));
    await store(key, { ...current, entries: current.entries.filter((item) => item.id !== entry.id) });
  };
  return { note, edit, load, loaded, failed, keep: (text: string) => keep(key, text),
    versions, selected, pickVersion: picked.set, restore, discard };
}
