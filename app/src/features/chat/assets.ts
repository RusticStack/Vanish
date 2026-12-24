// Where the pictures and files of a chat are loaded from.
import { Clipboard, computed, effect, openUrl, signal } from "nsh";
import { FileDialog } from "nsh/desktop";
import type { ChatAddress, ChatAssetKind } from "vanish-native";
import { attempt, chatKey } from "../../shell/api";
import { copyReference } from "../../shell/copy";
import { fullPath, openFile, relativePath } from "../../shell/files";
import { toast, type MenuEntry } from "../../ui";
import { openWeb } from "./links";
import { once, type ChatView } from "./view";

/** A picture or file: one with an address of its own, or one its server keeps. */
export interface Asset {
  kind: ChatAssetKind | "web";
  /** The address, the attachment, the path, or the call whose output it is part of. */
  at: string;
  /** Which picture of an output. */
  index?: number;
  name: string;
  /** Left out for a picture. */
  media?: "video" | "audio";
}

const played: Record<string, Asset["media"]> = { mp4: "video", m4v: "video", mov: "video", webm: "video", mkv: "video", mp3: "audio", m4a: "audio", wav: "audio", ogg: "audio", flac: "audio" };
export const mediaOf = (address: string) => played[/\.(\w+)(?:[?#].*)?$/.exec(address)?.[1]?.toLowerCase() ?? ""];

const web = /^(https?:|data:image\/)/i;

/** A percent sign in a file's name need not begin a code. */
const decoded = (path: string) => {
  try {
    return decodeURIComponent(path);
  } catch {
    return path;
  }
};

/** What an address in a message names. */
export function assetAt(address: string, name: string): Asset {
  const media = mediaOf(address);
  if (web.test(address)) return { kind: "web", at: address, name, media };
  const path = address.replace(/^(sandbox:|file:\/\/)/i, "").replace(/^\/([a-z]:)/i, "$1");
  return { kind: "file", at: address === path ? path : decoded(path), name, media };
}

// Asked again this long before an address ends.
const EARLY = 60_000;

/** Addresses of the servers' copies, while the app runs. */
const known = new Map<string, Promise<ChatAddress>>();

const nameOf = (view: ChatView, asset: Asset) => [view.chat ? chatKey(view.chat) : "", asset.kind, asset.at, asset.index ?? 0].join("|");

export async function addressOf(view: ChatView, asset: Asset, again = false): Promise<string> {
  if (asset.kind === "web") return asset.at;
  const key = nameOf(view, asset);
  const held = again ? undefined : await known.get(key);
  if (held && held.expiresAt - EARLY > Date.now()) return held.url;
  const asked = view.feed.asset(asset.kind, asset.at, asset.index ?? null);
  known.set(key, asked);
  asked.catch(() => known.delete(key));
  return (await asked).url;
}

/** A picture as it loads: its address once that is known, and whether it cannot be shown. A cell is given other pictures. */
export function loading(view: ChatView, asset: () => Asset) {
  const at = (wanted: Asset) => (wanted.kind === "web" ? wanted.at : null);
  const src = signal<string | null>(at(once(asset)));
  const failed = signal(false);
  let retried = false;
  let asked = 0;
  const ask = (wanted: Asset, again: boolean) => {
    const mine = ++asked;
    addressOf(view, wanted, again).then(
      (address) => {
        if (mine === asked) src.set(address);
      },
      () => {
        if (mine === asked) failed.set(true);
      },
    );
  };
  const name = computed(() => nameOf(view, asset()));
  effect(() => {
    name();
    const wanted = once(asset);
    asked += 1;
    retried = wanted.kind === "web";
    failed.set(false);
    src.set(at(wanted));
    if (!retried) ask(wanted, false);
  });
  return {
    src,
    failed,
    /** The address may have ended early: one new one. */
    onError() {
      if (retried) failed.set(true);
      else {
        retried = true;
        ask(once(asset), true);
      }
    },
  };
}

/** Opens the server's copy in the web browser. */
export async function openOutside(view: ChatView, asset: Asset) {
  const url = await addressOf(view, asset);
  if (!(await openUrl(url)).opened) throw new Error("The browser could not be started.");
}

/** Asks where to, and saves the server's copy there. */
export async function save(view: ChatView, asset: Asset) {
  if (asset.kind === "web") return;
  const path = await FileDialog.saveFile({ fileName: asset.name || "image.png" });
  if (path) await view.feed.saveAsset(asset.kind, asset.at, asset.index ?? null, path);
}

/** Attaches it to the message that is written in the chat. */
export async function addToChat(view: ChatView, asset: Asset) {
  if (asset.kind !== "web") await view.feed.attach(asset.kind, asset.at, asset.index ?? null, asset.name || (asset.media ? "Media" : "image.png"));
}

/** Puts the picture itself on the clipboard. */
async function copyPicture(view: ChatView, asset: Asset) {
  const src = asset.kind === "web" ? asset.at : await view.feed.picture(asset.kind, asset.at, asset.index ?? null);
  await Clipboard.writeImage(src);
  toast({ type: "success", title: "Image copied" });
}

const isWebPage = /^https?:/i;

/** What a right click on a picture or video offers. */
export function mediaMenu(view: ChatView, asset: Asset): MenuEntry[] {
  const what = asset.media ?? "image";
  const inside = asset.kind === "file" ? relativePath(view.chat, asset.at) : null;
  return [
    asset.kind === "file" && { label: "Copy full path", icon: "copy", onSelect: () => void fullPath(view.chat, asset.at).then((path) => copyReference(path, "Full path")) },
    asset.kind === "web" && isWebPage.test(asset.at) && { label: "Copy URL", icon: "copy", onSelect: () => void copyReference(asset.at, "URL") },
    inside !== null && { label: "Copy relative path", icon: "copy", onSelect: () => void copyReference(inside, "Relative path") },
    asset.kind === "file" && { label: "Open in file viewer", icon: "panel-right-open", onSelect: () => void openFile(view.chat, asset.at, { in: "panel" }) },
    asset.kind === "web" && isWebPage.test(asset.at) && { label: "Open in browser", icon: "external-link", onSelect: () => void openWeb(asset.at) },
    asset.kind !== "web" && { label: `Save ${what}`, icon: "download", onSelect: () => void attempt(`Could not save ${what}`, save(view, asset)) },
    !asset.media && !(asset.kind === "web" && isWebPage.test(asset.at)) && { label: "Copy image", icon: "image", onSelect: () => void attempt("Could not copy image", copyPicture(view, asset)) },
  ];
}
