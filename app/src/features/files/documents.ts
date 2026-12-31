// Trees and files kept in Rust, as signals. They stay when their tab leaves the screen, so that coming
// back shows them at once, at their place.
import { cleanup, computed, effect, signal, untracked, type Accessor, type Signal } from "nsh";
import type { EditorSelection } from "nsh/base";
import { Explorer, OpenFile, type FileState, type TreeState } from "vanish-native";
import { deferPart, loadPart, markUnsaved, writePart } from "../../shell/api";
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
  values() {
    return this.#all.values();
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
  /** Keep a local copy if the write has not arrived yet. */
  remember: () => void;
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

const dirty = () => [...documents.values()].filter((document) => document.rust.state().unsaved);
export const unsavedFiles = () => dirty().map((document) => document.path);

let onSave: (() => void) | null = null;

/** Before stopping a server, give even hidden editors a chance to finish. A
 * disconnected server must not keep the user waiting for a network timeout. */
export async function saveDocuments() {
  for (const document of dirty()) {
    document.remember();
    document.rust.save();
  }
  const pending = () => dirty().some((document) => document.rust.state().saving);
  if (!pending()) return;
  await new Promise<void>((done) => {
    const finish = () => {
      clearTimeout(timer);
      onSave = null;
      done();
    };
    const timer = setTimeout(finish, 2_000);
    onSave = () => {
      if (!pending()) finish();
    };
  });
}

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

function openDocument(key: string, server: string, folder: string, path: string): Document {
  const rust = new OpenFile(server, folder, path);
  const storage = "vanish.file-draft." + key;
  let ended = false;
  let kept = false;
  const forget = () => {
    if (!kept) return;
    kept = false;
    void writePart(storage, () => null);
  };
  const { state, end } = instanceState(rust, () => rust.state(), () => {
    if (!untracked(state).unsaved) forget();
    made.tell();
    onSave?.();
  });
  const snapshot = () => {
    const copy = rust.draft();
    return copy ? JSON.stringify(copy) : null;
  };
  const remember = () => {
    kept = true;
    deferPart(storage, snapshot);
  };
  const made: Document = {
    key, server, folder, path, rust, state, offset: 0, readOffset: 0, selections: null, shown: 0, remember,
    tell: () => {},
    end() {
      // Only a clean document is evicted. Its last notification may not have arrived.
      forget();
      ended = true;
      end();
    },
  };
  made.tell = tellFailures(made);
  if (folder.startsWith(ATTACHED)) void rust.run();
  else loadPart(storage, (stored) => {
    if (ended) return;
    if (stored) {
      const draft = JSON.parse(stored);
      if (typeof draft?.original !== "string" || typeof draft.text !== "string") throw new Error("Unreadable file draft");
      kept = true;
      rust.recover(draft);
    }
    void rust.run();
  });
  return made;
}

/** An open file, while the caller is on screen. What was typed is written when it leaves. */
export function useDocument(at: Accessor<{ server: string; folder: string; path: string } | null>): Accessor<Document | null> {
  const key = computed(() => (at() ? JSON.stringify([at()!.server, at()!.folder, at()!.path]) : null));
  const shown = computed<Document | null>(() => {
    const now = key();
    if (now === null) return null;
    const [server, folder, path] = JSON.parse(now) as [string, string, string];
    return untracked(() => documents.take(now, () => openDocument(now, server, folder, path)));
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
