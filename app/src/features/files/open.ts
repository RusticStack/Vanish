// The way every part of the app opens a file, a diff or an editor.
import { Clipboard } from "nsh";
import { findProject, findThread, openSurface, type ChatRef } from "../../shell/api";
import { toast, type MenuEntry } from "../../ui";

/** A place in a file. Lines and columns count from 1. */
export interface FilePlace {
  line?: number;
  endLine?: number;
  column?: number;
}

export interface OpenFileOptions extends FilePlace {
  /** Left out: what the setting "File links" says. */
  in?: "dialog" | "panel";
  /** A tab in italics that the next one takes over. */
  preview?: boolean;
}

const fileName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

/** `path` is relative to the chat's checkout, or absolute. A folder opens in the tree. */
export function openFile(_chat: ChatRef | null, path: string, _options: OpenFileOptions = {}) {
  openSurface("file", { resource: path, title: fileName(path) });
}

const folderOf = (chat: ChatRef | null) => {
  const thread = chat ? findThread(chat) : undefined;
  return thread ? findProject(thread.server, thread.projectId)?.path : undefined;
};

/** The entries of the menu on a file's name or link, in the original's order. */
export function fileMenu(chat: ChatRef | null, path: string, place: FilePlace = {}): MenuEntry[] {
  const absolute = /^([a-z]:[\\/]|[\\/])/i.test(path);
  const folder = folderOf(chat);
  const copy = async (text: string, what: string) => {
    if ((await Clipboard.writeText(text)) === "failed") toast({ type: "error", title: `Failed to copy ${what}` });
  };
  return [
    { label: "Open", icon: "file-text", onSelect: () => openFile(chat, path, place) },
    !absolute && { label: "Copy relative path", icon: "copy", onSelect: () => void copy(place.line ? `${path}:${place.line}` : path, "relative path") },
    { label: "Copy full path", icon: "copy", onSelect: () => void copy(absolute || !folder ? path : `${folder}/${path}`, "full path") },
  ];
}
