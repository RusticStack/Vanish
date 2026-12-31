// NSH storage operations may finish out of order. Serialize each key independently.
import { cleanup, signal, Storage, untracked, type Signal } from "nsh";
import { recent } from "./recent";
import { dismissToast, toast } from "../ui/toast";

// Loading a saved value leaves the cell untouched. Typing and then undoing during
// recovery still counts as editing, even if the value is back where it started.
const edited = new WeakSet<object>();
export const wasEdited = (cell: object) => edited.has(cell);

export function editPart<T>(cell: Signal<T>, value: T) {
  edited.add(cell);
  cell.set(value);
}

/** Loaded drafts may be large. Keep a short history plus the cells still displayed, loading,
 * being edited, or being written. An older reader must always see the same cell. */
export function draftValues<T>(prefix: string, initial: T, restore: (key: string, slot: Signal<T>, stored: string) => void) {
  const values = recent<Signal<T>>(64);
  const entry = (key: string) => {
    const held = values.get(key);
    if (held) {
      values.set(key, held);
      return held;
    }
    const made = signal<T>(initial);
    values.set(key, made);
    loadPart(prefix + key, (stored) => {
      if (stored !== null) restore(key, made, stored);
    });
    return made;
  };
  function read(key: string) {
    const cell = entry(key);
    // A redraw releases its listener before subscribing again. Keep the same cell across
    // that gap, even if an unrelated batch just evicted its key.
    cleanup(() => values.set(key, cell));
    return cell();
  }
  async function loaded(key: string) {
    const cell = entry(key);
    await readPart(prefix + key);
    return untracked(cell);
  }
  return { entry, read, loaded };
}

type Load = (stored: string | null) => void;
type Write = () => string | null;
const loading = new Map<string, Promise<void>>();
const unread = new Map<string, Load>();
const dirty = new Map<string, Write>();
const saving = new Map<string, Promise<boolean>>();
const problems = new Set<string>();
const NOTICE = "draft-storage";

function problem(key: string, error: unknown) {
  problems.add(key);
  console.warn("Local draft storage failed", error);
  toast({
    id: NOTICE,
    type: "error",
    title: "Could not read or save a draft",
    description: "Keep Vanish open. Some changes are only in memory.",
    actions: [{ label: "Retry", onPress: () => void flushParts() }],
  });
}

function ok(key: string) {
  if (problems.delete(key) && !problems.size) dismissToast(NOTICE);
}

export function loadPart(key: string, apply: Load) {
  unread.set(key, apply);
  loading.set(key, Storage.getItem(key).then((stored) => {
    apply(stored);
    unread.delete(key);
    if (!dirty.has(key)) ok(key);
  }).catch((error) => problem(key, error)).finally(() => loading.delete(key)));
}

export async function readPart(key: string) {
  const retry = unread.get(key);
  if (retry && !loading.has(key)) loadPart(key, retry);
  await loading.get(key);
  if (unread.has(key)) throw new Error("Retry reading the saved draft first.");
}

async function drain(key: string): Promise<boolean> {
  await loading.get(key);
  try {
    if (unread.has(key)) return false;
    for (;;) {
      const revision = dirty.get(key);
      if (!revision) return true;
      try {
        const value = revision();
        if (value === null) await Storage.removeItem(key);
        else await Storage.setItem(key, value);
      } catch (error) {
        problem(key, error);
        if (revision === dirty.get(key)) return false;
        continue;
      }
      if (revision === dirty.get(key)) {
        dirty.delete(key);
        if (!dirty.size) cancelTimers();
        ok(key);
        return true;
      }
    }
  } finally {
    saving.delete(key);
  }
}

function save(key: string): Promise<boolean> {
  const active = saving.get(key);
  if (active) return active;
  const pending = drain(key);
  saving.set(key, pending);
  return pending;
}

function mark(key: string, value: Write) {
  // A second edit can arrive during the write, even with the same reader.
  dirty.set(key, saving.has(key) ? () => value() : value);
}

/** Read the latest value after any pending load, including changes made during the load. */
export function writePart(key: string, value: Write) {
  mark(key, value);
  return save(key);
}

let pause: number | null = null;
let deadline: number | null = null;

/** Take large snapshots in a pause. Continuous typing must still leave a recent copy. */
export function deferPart(key: string, value: Write) {
  mark(key, value);
  if (pause !== null) clearTimeout(pause);
  pause = setTimeout(() => void flushParts(), 250);
  deadline ??= setTimeout(() => void flushParts(), 2_000);
}

function cancelTimers() {
  if (pause !== null) clearTimeout(pause);
  if (deadline !== null) clearTimeout(deadline);
  pause = deadline = null;
}

export async function flushParts() {
  cancelTimers();
  for (const [key, apply] of unread) if (!loading.has(key)) loadPart(key, apply);
  // Another panel may have been edited while an earlier key was being saved.
  while (dirty.size) {
    const saved = await Promise.all([...dirty.keys()].map(save));
    if (!saved.every(Boolean)) return false;
  }
  return true;
}
