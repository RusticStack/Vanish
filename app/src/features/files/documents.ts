// Trees and files kept in Rust, as signals. They stay when their tab leaves the screen, so that coming
// back shows them at once, at their place.
import { cleanup, computed, effect, signal, untracked, type Accessor, type Signal } from "nsh";
import type { EditorSelection } from "nsh/base";
import { Explorer, OpenFile, type FileState, type TreeState } from "vanish-native";
import { markUnsaved } from "../../shell/api";
import { instanceState, type InstanceState } from "../../shell/instance";
import { toast } from "../../ui";
import type { OpenArchive } from "./archive";
import type { OpenDatabase } from "./database";
import { keepOpenFolders, openFolders } from "./state";

/** The last `held` values, the oldest given to `end`. */
class Kept<T> {
  #all = new Map<string, T>();
  constructor(
    readonly held: number,
    readonly end: (value: T) => boolean,
  ) {}
  take(key: string, make: () => T): T {
    const value = this.#all.get(key) ?? make();
    this.#all.delete(key);
    this.#all.set(key, value);
    return value;
  }
  /** Lets go of the oldest that `end` agrees to end, never of the one taken last. */
  trim() {
    for (const [key, value] of [...this.#all].slice(0, -1)) {
      if (this.#all.size <= this.held) return;
      if (this.end(value)) this.#all.delete(key);
    }
  }
}

export interface Folder extends InstanceState<TreeState> {
  key: string;
  rust: Explorer;
  query: Signal<string>;
  selected: Signal<string | null>;
}

const folders = new Kept<Folder>(4, (folder) => {
  folder.end();
  return true;
});

/** The tree of a folder, while the caller is on screen. */
export function useFolder(at: Accessor<{ server: string; path: string } | null>): Accessor<Folder | null> {
  const key = computed(() => (at() ? JSON.stringify([at()!.server, at()!.path]) : null));
  const shown = computed<Folder | null>(() => {
    const now = key();
    if (now === null) return null;
    const [server, path] = JSON.parse(now) as [string, string];
    return untracked(() =>
      folders.take(now, () => {
        const rust = new Explorer(server, path, [...openFolders(now)]);
        const { state, end } = instanceState(rust, () => rust.state());
        void rust.run();
        return { key: now, rust, state, end, query: signal(""), selected: signal<string | null>(null) };
      }),
    );
  });
  effect(() => {
    const folder = shown();
    if (!folder) return;
    folder.rust.watch(true);
    cleanup(() => {
      folder.rust.watch(false);
      keepOpenFolders(folder.key, folder.rust.openFolders());
      folders.trim();
    });
  });
  return shown;
}

export interface Document extends InstanceState<FileState> {
  key: string;
  server: string;
  folder: string;
  path: string;
  rust: OpenFile;
  /** How far it is scrolled, and where the carets are. */
  offset: number;
  /** The same for its rendered view. */
  readOffset: number;
  selections: EditorSelection[] | null;
  /** What is inside it, once its view asked for that. */
  archive?: OpenArchive;
  database?: OpenDatabase;
  /** On screen somewhere. */
  shown: number;
  /** Says what could not be saved, once. */
  tell: () => void;
}

const documents = new Kept<Document>(12, (document) => {
  // The change notification can still be on its way when a tab closes.
  if (document.shown > 0 || document.rust.state().unsaved) return false;
  document.end();
  document.archive?.rust.dispose();
  document.database?.rust.dispose();
  return true;
});

function tellFailures(document: Document) {
  let told = "";
  return () => {
    if (document.folder.startsWith(ATTACHED)) return;
    const { conflict, problem, unsaved } = untracked(document.state);
    markUnsaved(`file:${document.path}`, unsaved);
    const now = conflict ? "conflict" : (problem ?? "");
    // The strip above the text says it while the file is on screen.
    if (now === told || (conflict && document.shown > 0)) return;
    told = now;
    if (!now) return;
    toast({
      type: "error",
      title: "Could not save file",
      description: conflict ? `${document.path} changed on disk while you were editing. Open it again to choose which version to keep.` : now,
    });
  };
}

const ATTACHED = "attachment:";
/** Stands in place of the folder of a file that came with a message. */
export const attachedFolder = (id: string) => ATTACHED + id;

/** An open file, while the caller is on screen. What was typed is written when it leaves. */
export function useDocument(at: Accessor<{ server: string; folder: string; path: string } | null>): Accessor<Document | null> {
  const key = computed(() => (at() ? JSON.stringify([at()!.server, at()!.folder, at()!.path]) : null));
  const shown = computed<Document | null>(() => {
    const now = key();
    if (now === null) return null;
    const [server, folder, path] = JSON.parse(now) as [string, string, string];
    return untracked(() =>
      documents.take(now, () => {
        const rust = new OpenFile(server, folder, path);
        const { state, end } = instanceState(rust, () => rust.state(), () => made.tell());
        const made: Document = { key: now, server, folder, path, rust, state, end, offset: 0, readOffset: 0, selections: null, shown: 0, tell: () => {} };
        made.tell = tellFailures(made);
        void rust.run();
        return made;
      }),
    );
  });
  effect(() => {
    const document = shown();
    if (!document) return;
    document.shown++;
    document.rust.watch(true);
    cleanup(() => {
      document.shown--;
      document.rust.save();
      if (document.shown === 0) {
        document.rust.watch(false);
        document.tell();
      }
      documents.trim();
    });
  });
  return shown;
}
