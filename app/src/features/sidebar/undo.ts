// The way back from what took threads or drafts out of sight. The newest comes first, and what was
// done several times in a row goes back together.
import { cleanup, computed, effect, keymap, signal, untracked } from "nsh";
import { draftEdits, shortcutFor } from "../../shell/api";
import { keyContext } from "../../shell/keys/context";
import { toast } from "../../ui";
import { rowsWillMove } from "./motion";

const failures = {
  Settled: "Failed to undo settle",
  Snoozed: "Failed to undo snooze",
  Unpinned: "Failed to undo unpin",
  Archived: "Failed to undo archive",
  Discarded: "Failed to restore draft",
};
export type Past = keyof typeof failures;

interface Step {
  id: number;
  past: Past;
  /** The threads, or the draft, it was done to. */
  keys: ReadonlySet<string>;
  /** Pull requests that were watched no longer are. */
  unwatched?: boolean;
  back(keys: ReadonlySet<string>): Promise<void>;
  /** It is not offered any more and was not taken back. */
  over?(): void;
}

const OFFERED_FOR = 5_000;
const steps = signal<readonly Step[]>([]);
/** How often a message had been edited when the last step was offered. */
const offeredAt = signal(0);
let timer: number | null = null;
let serial = 0;

export const newStep = () => ++serial;

const latest = computed((): readonly Step[] => {
  const all = steps();
  let from = all.length;
  while (from > 0 && all[from - 1]!.past === all.at(-1)!.past) from -= 1;
  return all.slice(from);
});

/** What the notice offers to take back, and for how many. */
export const lastUndo = computed(() => {
  const group = latest();
  return group.length > 0
    ? { past: group[0]!.past, count: group.reduce((sum, step) => sum + step.keys.size, 0), unwatched: group.some((step) => step.unwatched === true) }
    : null;
});

export function offerUndo(step: Step) {
  steps.update((all) => [...all, step]);
  offeredAt.set(untracked(draftEdits));
  if (timer !== null) clearTimeout(timer);
  timer = setTimeout(() => {
    const all = untracked(steps);
    steps.set([]);
    for (const step of all) step.over?.();
  }, OFFERED_FOR);
}

/** Something newer happened to these: an older step would work against it. */
export function forgetUndo(keys: ReadonlySet<string>) {
  if (untracked(steps).length === 0) return;
  steps.update((all) =>
    all.flatMap((step) => {
      const rest = [...step.keys].filter((key) => !keys.has(key));
      return rest.length === step.keys.size ? [step] : rest.length > 0 ? [{ ...step, keys: new Set(rest) }] : [];
    }),
  );
}

/** It was not done after all. */
export const withdrawUndo = (id: number) => steps.update((all) => all.filter((step) => step.id !== id));

export async function undo() {
  const group = untracked(latest);
  if (group.length === 0) return;
  steps.update((all) => all.slice(0, all.length - group.length));
  rowsWillMove();
  for (const step of [...group].reverse()) {
    try {
      await step.back(step.keys);
    } catch (error) {
      toast({ type: "error", title: failures[step.past], description: error instanceof Error ? error.message : String(error) });
    }
  }
}

/** The next chat has the focus in its message field at once. The undo keys belong to the notice
 *  there until something is typed, and to the field from then on. */
export function useUndoKeys() {
  const claimed = computed(() => lastUndo() !== null && draftEdits() === offeredAt() && keyContext("composerFocus"));
  effect(() => {
    if (!claimed()) return;
    const keys = shortcutFor("thread.undo");
    if (keys) cleanup(keymap.bind(keys, () => void undo(), { overFocused: true, when: "always", scope: "app" }));
  });
}
