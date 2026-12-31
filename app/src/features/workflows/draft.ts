// A workflow file being edited, while the same file can change on the server.
import { batch, signal, untracked } from "nsh";
import type { WorkflowFileChange, WorkflowProblem } from "./data";

const same = (a: string, b: string) => a === b || ((a.includes("\r") || b.includes("\r")) && a.replaceAll("\r\n", "\n") === b.replaceAll("\r\n", "\n"));

export interface SavedDraft {
  base: string | null;
  text: string;
  queued: boolean;
}

export interface Draft {
  /** What the editor holds. */
  text: () => string;
  dirty: () => boolean;
  saving: () => boolean;
  queued: () => boolean;
  queue: () => void;
  snapshot: () => SavedDraft;
  /** Somebody else changed the file under these edits. */
  stale: () => boolean;
  conflict: () => { source: string | null } | null;
  /** Why the text was refused, or why it does not run. */
  problems: () => readonly WorkflowProblem[];
  /** The last save wrote the file. */
  written: () => boolean;
  failure: () => string | null;
  /** It was saved here and nothing was wrong with it. */
  running: () => boolean;
  /** Another number whenever the editor has to show `text` anew. */
  adopted: () => number;
  type: (text: string) => void;
  /** The file as it is on the server now. */
  disk: (source: string | null) => void;
  /** The server read the files again and this one loads. */
  loaded: () => void;
  adopt: () => void;
  save: (write: (text: string, ifSource: string | null) => Promise<WorkflowFileChange>) => Promise<void>;
}

/** A null source means there was no file. An empty file is a different starting point. */
export function draftOf(source: string | null, start: string | null, changed: (when: "now" | "later") => void = () => {}, waiting = false): Draft {
  // What the edits began from, and the file as it was last seen.
  let baseline = source;
  let seen = source;
  const text = signal(start ?? source ?? "");
  const dirty = signal(source === null || (start !== null && !same(start, source)));
  const stale = signal<{ source: string | null } | null>(null);
  const queued = signal(waiting);
  const saving = signal<string | null>(null);
  const problems = signal<readonly WorkflowProblem[]>([]);
  const written = signal(false);
  const failure = signal<string | null>(null);
  const saved = signal(false);
  const adopted = signal(0);
  const adopt = () =>
    batch(() => {
      baseline = seen;
      text.set(seen ?? "");
      dirty.set(false);
      queued.set(false);
      stale.set(null);
      problems.set([]);
      failure.set(null);
      saved.set(false);
      adopted.update((n) => n + 1);
      changed("now");
    });

  return {
    text,
    dirty,
    saving: () => saving() !== null,
    queued,
    queue() {
      if (!untracked(dirty) || untracked(saving) !== null || untracked(stale)) return;
      queued.set(true);
      changed("now");
    },
    snapshot() {
      // An undo while saving must survive even if the write arrives after quit.
      const sent = saving();
      const base = sent !== null && !dirty() ? sent : baseline;
      return { base, text: text(), queued: queued() || (sent === text() && !stale()) };
    },
    stale: () => stale() !== null,
    conflict: stale,
    problems,
    written,
    failure,
    running: () => saved() && problems().length === 0 && failure() === null,
    adopted,
    type(next) {
      // With every edit undone nothing of the person's own is left: the changed file shows.
      const before = untracked(text);
      if (next === before) return;
      const clean = baseline !== null && same(next, baseline);
      if (clean && untracked(stale) && untracked(saving) === null) return adopt();
      // The copy on disk must stop asking for a save as soon as the user edits again.
      const cancels = untracked(queued) || untracked(saving) === before;
      batch(() => {
        queued.set(false);
        text.set(next);
        dirty.set(!clean);
        changed(clean || cancels ? "now" : "later");
      });
    },
    disk: (next) =>
      untracked(() => {
        if (next === seen) return;
        seen = next;
        const sent = saving();
        if (sent !== null) {
          if (next !== sent) stale.set({ source: next });
        } else if (next === baseline) stale.set(null);
        else if (next !== null && same(next, text())) adopt();
        else if (dirty() || next === null) {
          queued.set(false);
          stale.set({ source: next });
          changed("now");
        } else adopt();
      }),
    loaded: () => {
      if (untracked(written)) problems.set([]);
    },
    adopt,
    save: (write) =>
      untracked(async () => {
        if (!dirty() || saving() !== null) return;
        const sent = text();
        // Saving over a change that was already shown is a choice; one that lands meanwhile is not.
        const overwritten = stale();
        const expected = overwritten ? overwritten.source : baseline;
        batch(() => {
          saving.set(sent);
          queued.set(false);
          failure.set(null);
          changed("now");
        });
        try {
          const change = await write(sent, expected);
          batch(() => {
            problems.set(change.problems);
            written.set(change.changed);
            if (!change.changed) return;
            baseline = sent;
            dirty.set(!same(text(), sent));
            if (untracked(stale) === overwritten) {
              seen = sent;
              stale.set(null);
            }
            saved.set(true);
          });
        } catch (error) {
          // With a lost reply the undo still has to be checked against the disk.
          if (!dirty()) {
            baseline = sent;
            if (stale() === overwritten) seen = sent;
            dirty.set(true);
          }
          failure.set(error instanceof Error ? error.message : String(error));
        }
        saving.set(null);
        changed("now");
      }),
  };
}

export const newFile = (name: string) => `name: ${name.replace(/\.ya?ml$/, "")}
version: 1

steps:
  - id: first
    run: echo Hello
  # - id: write
  #   agent: What to do.
  #   project: /path/to/project
`;
