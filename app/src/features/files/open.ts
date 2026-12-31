// The way every part of the app opens a file, shows it in the file manager or hands it to an editor.
import { Clipboard, openUrl, signal, untracked, type Signal } from "nsh";
import { ChatFolder, Editors, Files, type ChatFolderState, type EditorChoice } from "vanish-native";
import { attempt, findThread, localKey, openSurface, route, saveAs, setting, shareAs, type ChatRef } from "../../shell/api";
import { openServerFile } from "../../shell/browser";
import { onPhone, toast, type MenuEntry } from "../../ui";
import { fileName, insideOf, isAbsolute, wholePath } from "./paths";
import { chooseEditor, chosenEditor } from "./state";

export { chooseEditor };

/** A place in a file. Lines and columns count from 1. */
export interface FilePlace {
  line?: number;
  endLine?: number;
  column?: number;
}

interface OpenFileOptions extends FilePlace {
  /** Left out: what the setting "File links" says. */
  in?: "dialog" | "panel";
  /** A tab in italics that the next one takes over. */
  preview?: boolean;
  /** The path is one the server gave: it is not looked up first. */
  exact?: boolean;
}

/** The folder a chat works in; without a chat that of the new chat on screen. */
export interface Workspace {
  server: string;
  chat: ChatRef | null;
  projectId: string | null;
}
export function workspaceOf(chat: ChatRef | null): Workspace {
  if (chat) return { server: chat.server, chat, projectId: findThread(chat)?.projectId ?? null };
  const at = untracked(route);
  return at.name === "draft" ? { server: at.server, chat: null, projectId: at.projectId } : { server: localKey(), chat: null, projectId: null };
}

export function folderNow(at: Workspace): ChatFolderState {
  const folder = new ChatFolder(at.server, at.chat?.thread ?? null, at.projectId);
  const now = folder.now();
  folder.dispose();
  return now;
}

/** The folder that a search looks through, null without a project. */
export function projectFolder(at: Workspace) {
  const now = folderNow(at);
  return now.path ? { server: at.server, projectId: at.projectId, folder: now.path } : null;
}

/** The file in the dialog over the app. */
export const dialogFile = signal<{ at: Workspace; path: string; place?: FilePlace & { request: number } } | null>(null);
/** The folder the tree has to show. */
export const wantedFolder = signal<string | null>(null);
let requests = 0;

/** `path` is relative to the chat's folder, or absolute. A folder opens in the tree. */
export async function openFile(chat: ChatRef | null, path: string, options: OpenFileOptions = {}) {
  const request = ++requests;
  const at = workspaceOf(chat);
  const folder = folderNow(at).path;
  let target = folder ? insideOf(folder, path) : path;
  let isFolder = target === "" || target === ".";
  if (folder && !options.exact && !isFolder) {
    const found = await Files.locate(at.server, folder, target, chat?.thread ?? null).catch(() => null);
    // Something else was opened meanwhile.
    if (request !== requests) return;
    if (found) {
      target = found.path;
      isFolder = found.folder;
    }
  }
  if (isFolder) {
    dialogFile.set(null);
    wantedFolder.set(target === "." ? "" : target);
    return openSurface("files");
  }
  const { line, endLine, column } = options;
  const place = line ? { line, endLine, column } : undefined;
  if ((options.in ?? untracked(() => setting("fileLinkOpenTarget"))) === "dialog") {
    return dialogFile.set({ at, path: target, place: place && { ...place, request } });
  }
  dialogFile.set(null);
  openSurface("file", { resource: target, title: fileName(target), preview: options.preview, place, replaces: "files" });
}

/** A file or a long text that came with a message, by its id. */
export const openAttachment = (id: string, name: string) => openSurface("attachment", { resource: id, title: name });

/** The path of a file in the chat's folder; null for one that lies elsewhere. */
export function relativePath(chat: ChatRef | null, path: string) {
  const { path: folder } = folderNow(workspaceOf(chat));
  const inside = folder ? insideOf(folder, path) : path;
  return isAbsolute(inside) ? null : inside;
}

/** The whole path of a file of the chat, as its machine writes it. */
export async function fullPath(chat: ChatRef | null, path: string) {
  return wholePath(folderNow(workspaceOf(chat)).path ?? "", path);
}

export async function copyText(text: string, what: string) {
  if ((await Clipboard.writeText(text)) === "failed") toast({ type: "error", title: `Failed to copy ${what}` });
}

/** Saves a copy on this computer. */
export function saveCopy(server: string, folder: string, path: string) {
  return attempt("Could not save the file", saveAs(fileName(path), (target) => Files.save(server, folder, path, target)));
}

/** Puts the file itself on the clipboard, for a folder, a mail or a chat. It has to be a file of this computer. */
export const copyFile = (path: string) => attempt("Could not copy the file", Files.copy(path).then(() => void toast({ type: "success", title: "File copied" })));

/** What to do with a copy of a file. */
export const copyEntries = (server: string, folder: string, path: string, local = false): MenuEntry[] => [
  local && { label: "Copy file", icon: "copy", onSelect: () => void copyFile(wholePath(folder, path)) },
  { label: "Save a copy…", icon: "download", onSelect: () => void saveCopy(server, folder, path) },
  onPhone() && {
    label: "Share…",
    icon: "share-2",
    onSelect: () => void attempt("Could not share the file", shareAs(fileName(path), (target) => Files.save(server, folder, path, target))),
  },
];

/** The same for a file of a chat. */
export function saveCopyOf(chat: ChatRef | null, path: string) {
  const at = workspaceOf(chat);
  return saveCopy(at.server, folderNow(at).path ?? "", path);
}

/** Copies a file of a chat itself; null for one on another computer. */
export function copyFileOf(chat: ChatRef | null, path: string) {
  const folder = folderNow(workspaceOf(chat));
  return folder.local ? () => void copyFile(wholePath(folder.path ?? "", path)) : null;
}

const FILE_MANAGER = "file-manager";
const found = new Map<string, Signal<readonly EditorChoice[]>>();

/** The editors of a server's machine, empty until they are known. */
export function editorsOf(server: string): readonly EditorChoice[] {
  let list = found.get(server);
  if (!list) {
    list = signal<readonly EditorChoice[]>([]);
    found.set(server, list);
    const made = list;
    Editors.list(server).then(
      (all) => made.set(all),
      (error) => {
        found.delete(server);
        console.warn("the editors could not be listed", error);
      },
    );
  }
  return list();
}

/** The one the user chose last, else the first. */
export function preferredEditor(server: string): EditorChoice | null {
  const all = editorsOf(server);
  return all.find((editor) => editor.id === chosenEditor()) ?? all.find((editor) => editor.id !== FILE_MANAGER) ?? null;
}

export const revealLabel = (windows: boolean) => (windows ? "Reveal in File Explorer" : "Reveal in Files");

export const reveal = (server: string, path: string) => attempt("Unable to show the file", Editors.reveal(server, path));

/** Opens a page in the app's own browser. */
export const openPage = (server: string, folder: string, path: string) =>
  attempt("Unable to open file in browser", Files.url(server, folder, path).then((url) => void openServerFile(url)));

/** Opens a whole path in an editor of its machine: a folder, or with a place a file. */
export function openInEditor(server: string, path: string, editor: EditorChoice, place?: FilePlace) {
  const open = async () => {
    // Another computer is reached through an address of the editor on this one.
    const address = await Editors.open(server, path, editor.id, place !== undefined, place?.line ?? null, place?.column ?? null);
    if (address && !(await openUrl(address)).opened) throw new Error(`${editor.name} could not be started.`);
  };
  return attempt(`Could not open in ${editor.name}`, open());
}

/** The same for a file: the file manager shows it in its folder. */
export const openFileIn = (server: string, path: string, editor: EditorChoice, place: FilePlace = {}) =>
  editor.id === FILE_MANAGER ? reveal(server, path) : openInEditor(server, path, editor, place);

/** Opens a chat's file, or its folder, in the preferred editor. */
export async function openFavorite(chat: ChatRef | null, path = "", place: FilePlace = {}) {
  const at = workspaceOf(chat);
  const folder = folderNow(at).path;
  const editor = preferredEditor(at.server);
  if (!folder) return;
  if (!editor) return void toast({ type: "error", title: "No editor found", description: "Install one that Vanish knows, such as VS Code or Zed." });
  if (path) await openFileIn(at.server, wholePath(folder, path), editor, place);
  else await openInEditor(at.server, folder, editor);
}

/** "Open with": every editor and which one is preferred, and for a file the system's own program. A folder has no `place`. */
export function editorEntries(server: string, path: string, place?: FilePlace): MenuEntry[] {
  const all = editorsOf(server);
  const system = place && all.find((editor) => editor.id === FILE_MANAGER);
  return [
    ...all
      .filter((editor) => editor.id !== FILE_MANAGER)
      .map((editor) => ({
        label: editor.name,
        checked: editor.id === preferredEditor(server)?.id,
        onSelect: () => {
          chooseEditor(editor.id);
          void openInEditor(server, path, editor, place);
        },
      })),
    // The file manager opens a file as a double click in it does.
    system && { label: "Default app", onSelect: () => void openInEditor(server, path, { ...system, name: "the default app" }, {}) },
  ];
}

/** What the file manager is called where the chat's files are, when that is this computer. */
export function revealLabelOf(chat: ChatRef | null) {
  const folder = folderNow(workspaceOf(chat));
  return folder.local ? revealLabel(folder.windows) : null;
}

export function revealIn(chat: ChatRef | null, path: string) {
  const at = workspaceOf(chat);
  void reveal(at.server, wholePath(folderNow(at).path ?? "", path));
}

/** The entries of the menu on a file's name or link. */
export function fileMenu(chat: ChatRef | null, path: string, place: FilePlace = {}): MenuEntry[] {
  const at = workspaceOf(chat);
  const folder = folderNow(at);
  const whole = wholePath(folder.path ?? "", path);
  const relative = folder.path ? insideOf(folder.path, path) : path;
  const editors = editorEntries(at.server, whole, place);
  return [
    { label: "Open", icon: "file-text", onSelect: () => void openFile(chat, path, place) },
    { label: "Open in side panel", icon: "panel-right-open", onSelect: () => void openFile(chat, path, { ...place, in: "panel" }) },
    /\.html?$/i.test(path) && { label: "Open in integrated browser", icon: "globe", onSelect: () => void openPage(at.server, folder.path ?? "", path) },
    editors.length > 0 && { label: "Open with", icon: "square-arrow-out-up-right", items: editors },
    folder.local && { label: revealLabel(folder.windows), icon: "folder-open", onSelect: () => void reveal(at.server, whole) },
    ...copyEntries(at.server, folder.path ?? "", path, folder.local),
    !isAbsolute(relative) && { label: "Copy relative path", icon: "copy", onSelect: () => void copyText(place.line ? `${relative}:${place.line}` : relative, "relative path") },
    { label: "Copy full path", icon: "copy", onSelect: () => void copyText(whole, "full path") },
  ];
}
