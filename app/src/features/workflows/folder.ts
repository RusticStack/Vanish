// The workflow files of a server, read again whenever the server says they changed.
import { cleanup, effect, signal, untracked, type Accessor } from "nsh";
import { workflows, type RunList, type WorkflowFiles, type WorkflowProblem } from "./data";
import { readEdits } from "./edits";
import { confirm } from "../../shell/api";

/** What the last delete said, on the page it belongs to: the file, or the list once it is gone. */
interface Refusal {
  at: string | null;
  problems: readonly WorkflowProblem[];
  deleted: boolean;
}

export interface Folder {
  server: string;
  files: Accessor<WorkflowFiles | null>;
  error: Accessor<string | null>;
  refusal: Accessor<Refusal | null>;
  read: () => Promise<void>;
  /** Asks first. True when the file is gone. */
  remove: (name: string) => Promise<boolean>;
}

export function folder(server: string, list: RunList): Folder {
  const files = signal<WorkflowFiles | null>(null);
  const error = signal<string | null>(null);
  const refusal = signal<Refusal | null>(null);
  let latest = 0;
  cleanup(() => (latest = -1));
  const read = async () => {
    if (latest < 0) return;
    const mine = (latest += 1);
    try {
      const [next] = await Promise.all([workflows.files(server), readEdits()]);
      if (mine !== latest) return;
      files.set(next);
      error.set(null);
    } catch (failure) {
      if (mine === latest) error.set(failure instanceof Error ? failure.message : String(failure));
    }
  };
  let seen: string | null = null;
  effect(() => {
    const { revision, away } = list.facts();
    const now = `${revision} ${away}`;
    if (now === seen) return;
    seen = now;
    if (!away) untracked(() => void read());
  });
  return {
    server,
    files,
    error,
    refusal,
    read,
    remove: async (name) => {
      const sure = await confirm({ title: `Delete ${name}?`, description: "The workflows it defines can no longer be started.", confirmLabel: "Delete", destructive: true });
      if (!sure) return false;
      try {
        const { changed, problems } = await workflows.deleteFile(server, name);
        refusal.set(problems.length > 0 ? { at: changed ? null : name, problems, deleted: changed } : null);
        if (changed) await read();
        return changed;
      } catch (failure) {
        refusal.set({ at: name, problems: [{ message: failure instanceof Error ? failure.message : String(failure) }], deleted: false });
        return false;
      }
    },
  };
}
