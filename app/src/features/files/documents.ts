// Trees and files kept in Rust, as signals. They stay when their tab leaves the screen, so that coming
// back shows them at once, at their place.
import { cleanup, computed, effect, signal, untracked, type Accessor, type Signal } from "nsh";
import type { EditorSelection } from "nsh/base";
import { Explorer, OpenFile, type FileState, type TreeState } from "vanish-native";
import { markUnsaved } from "../../shell/api";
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
  /** Lets go of the oldest that `end` agrees to end. */
  trim() {
    for (const [key, value] of [...this.#all]) {
      if (this.#all.size <= this.held) return;
      if (this.end(value)) this.#all.delete(key);
    }
  }
}

export interface Folder {
  key: string;
  rust: Explorer;
  state: Accessor<TreeState>;
  query: Signal<string>;
  selected: Signal<string | null>;
}

const folders = new Kept<Folder>(4, (folder) => {
  folder.rust.dispose();
  return true;
});

/** The tree of a folder, while the caller is on screen. */
export function useFolder(at: Accessor<{ server: string; path: string } | null>): Accessor<Folder | null> {
  const shown = signal<Folder | null>(null);
  const key = computed(() => (at() ? JSON.stringify([at()!.server, at()!.path]) : null));
  effect(() => {
    const now = key();
    if (now === null) return shown.set(null);
    const [server, path] = JSON.parse(now) as [string, string];
    const folder = untracked(() =>
      folders.take(now, () => {
        const rust = new Explorer(server, path, [...openFolders(now)]);
        const state = signal(rust.state());
        rust.onChange(() => state.set(rust.state()));
        void rust.run();
        return { key: now, rust, state, query: signal(""), selected: signal<string | null>(null) };
      }),
    );
    folder.rust.watch(true);
    shown.set(folder);
    cleanup(() => {
      folder.rust.watch(false);
      keepOpenFolders(now, folder.rust.openFolders());
      folders.trim();
    });
  });
  return shown;
}

export interface Document {
  key: string;
  server: string;
  folder: string;
  path: string;
  rust: OpenFile;
  state: Accessor<FileState>;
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
  if (document.shown > 0 || document.state().unsaved) return false;
  document.rust.dispose();
  document.archive?.rust.dispose();
  document.database?.rust.dispose();
  return true;
});

function tellFailures(document: Document) {
  let told = "";
  return () => {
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

/** An open file, while the caller is on screen. What was typed is written when it leaves. */
export function useDocument(at: Accessor<{ server: string; folder: string; path: string } | null>): Accessor<Document | null> {
  const shown = signal<Document | null>(null);
  const key = computed(() => (at() ? JSON.stringify([at()!.server, at()!.folder, at()!.path]) : null));
  effect(() => {
    const now = key();
    if (now === null) return shown.set(null);
    const [server, folder, path] = JSON.parse(now) as [string, string, string];
    const document = untracked(() =>
      documents.take(now, () => {
        const rust = new OpenFile(server, folder, path);
        const state = signal(rust.state());
        const made: Document = { key: now, server, folder, path, rust, state, offset: 0, readOffset: 0, selections: null, shown: 0, tell: () => {} };
        made.tell = tellFailures(made);
        rust.onChange(() => {
          state.set(rust.state());
          made.tell();
        });
        void rust.run();
        return made;
      }),
    );
    document.shown++;
    document.rust.watch(true);
    shown.set(document);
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
