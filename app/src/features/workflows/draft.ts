// A workflow file being edited, while the same file can change on the server.
import { batch, signal, untracked } from "nsh";
import type { WorkflowFileChange, WorkflowProblem } from "./data";

const same = (a: string, b: string) => a === b || a.replaceAll("\r\n", "\n") === b.replaceAll("\r\n", "\n");

export interface Draft {
  /** What the editor holds. */
  text: () => string;
  dirty: () => boolean;
  saving: () => boolean;
  /** Somebody else changed the file under these edits. */
  stale: () => boolean;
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
  disk: (source: string) => void;
  /** The server read the files again and this one loads. */
  loaded: () => void;
  adopt: () => void;
  save: (write: (text: string) => Promise<WorkflowFileChange>) => Promise<void>;
}

/** `start` is what a file that is not on the server yet begins as. */
export function draftOf(source: string, start: string | null): Draft {
  // What the edits began from, and the file as it was last seen.
  const baseline = signal(source);
  let seen = source;
  const text = signal(start ?? source);
  const stale = signal<{ source: string } | null>(null);
  const saving = signal<string | null>(null);
  const problems = signal<readonly WorkflowProblem[]>([]);
  const written = signal(false);
  const failure = signal<string | null>(null);
  const saved = signal(false);
  const adopted = signal(0);
  // Not computed: that would end with the editor that made it, and the draft outlives it.
  const dirty = () => !same(text(), baseline());

  const adopt = () =>
    batch(() => {
      baseline.set(seen);
      text.set(seen);
      stale.set(null);
      problems.set([]);
      failure.set(null);
      saved.set(false);
      adopted.update((n) => n + 1);
    });

  return {
    text,
    dirty,
    saving: () => saving() !== null,
    stale: () => stale() !== null,
    problems,
    written,
    failure,
    running: () => saved() && problems().length === 0 && failure() === null,
    adopted,
    type(next) {
      // With every edit undone nothing of the person's own is left: the changed file shows.
      if (untracked(stale) && untracked(saving) === null && same(next, untracked(baseline))) adopt();
      else text.set(next);
    },
    disk: (next) =>
      untracked(() => {
        if (next === seen) return;
        seen = next;
        const sent = saving();
        if (sent !== null) {
          if (next !== sent) stale.set({ source: next });
        } else if (next === baseline()) stale.set(null);
        else if (dirty()) stale.set({ source: next });
        else adopt();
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
        batch(() => {
          saving.set(sent);
          failure.set(null);
        });
        try {
          const change = await write(sent);
          batch(() => {
            problems.set(change.problems);
            written.set(change.changed);
            if (!change.changed) return;
            baseline.set(sent);
            if (untracked(stale) === overwritten) stale.set(null);
            saved.set(true);
          });
        } catch (error) {
          failure.set(error instanceof Error ? error.message : String(error));
        }
        saving.set(null);
      }),
  };
}

// Edits not saved yet, by server and file: leaving a file loses nothing.
const held = signal<ReadonlyMap<string, Draft>>(new Map());
const at = (server: string, name: string) => `${server}\n${name}`;

export const heldDraft = (server: string, name: string) => untracked(held).get(at(server, name)) ?? null;
export function holdDraft(server: string, name: string, draft: Draft | null) {
  const next = new Map(untracked(held));
  if (draft) next.set(at(server, name), draft);
  else next.delete(at(server, name));
  held.set(next);
}
export const heldNames = (server: string) => [...held().keys()].filter((key) => key.startsWith(`${server}\n`)).map((key) => key.slice(server.length + 1));

/** What a new file starts as. */
export const newFile = (name: string) => `name: ${name.replace(/\.ya?ml$/, "")}
version: 1

steps:
  - id: first
    run: echo Hello
  # - id: write
  #   agent: What to do.
  #   project: /path/to/project
`;
