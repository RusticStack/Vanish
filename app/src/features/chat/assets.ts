// Where the pictures and files of a chat are loaded from.
import { Clipboard, computed, effect, linkedSignal, openUrl } from "nsh";
import { ChatFeed, type ChatAddress, type ChatAssetKind } from "vanish-native";
import { attempt, chatKey, client, saveAs, shareAs } from "../../shell/api";
import { copyReference } from "../../shell/copy";
import { copyFileOf, fullPath, openFile, relativePath } from "../../shell/files";
import { onPhone, toast, type MenuEntry } from "../../ui";
import { once, type ChatView } from "./view";
import { openWeb } from "./web";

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
const mediaOf = (address: string) => played[/\.(\w+)(?:[?#].*)?$/.exec(address)?.[1]?.toLowerCase() ?? ""];

const web = /^(https?:|data:image\/)/i;
export const isWebPage = /^https?:/i;
export const isPicture = /\.(png|jpe?g|gif|webp|svg|avif|bmp|ico)(?:[?#].*)?$/i;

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

const nameOf = (view: ChatView, asset: Asset) => [chatKey(view.chat), asset.kind, asset.at, asset.index ?? 0].join("|");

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
  const name = computed(() => nameOf(view, asset()));
  const src = linkedSignal<string | null>(() => (name(), at(once(asset))));
  const failed = linkedSignal(() => (name(), false));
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
  const begin = () => {
    const wanted = once(asset);
    asked += 1;
    retried = wanted.kind === "web";
    if (!retried) ask(wanted, false);
  };
  effect(() => {
    name();
    begin();
  });
  const connected = computed(() => !client().connections().some((one) => one.server === view.chat.server && !one.connected));
  // What could not load without the server gets another try once that is back.
  effect(() => {
    if (!connected() || !once(failed)) return;
    failed.set(false);
    begin();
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

function fileName(asset: Asset) {
  if (/\.\w{2,5}$/.test(asset.name)) return asset.name;
  const last = isWebPage.test(asset.at) ? decoded(asset.at.replace(/[?#].*$/, "").split("/").at(-1)!) : "";
  if (/\.\w{2,5}$/.test(last)) return last;
  const ending = /^data:image\/(\w+)/i.exec(asset.at)?.[1] ?? "png";
  return `${asset.name || "image"}.${ending === "jpeg" ? "jpg" : ending}`;
}

/** What stands at an address of the web. */
async function load(asset: Asset) {
  const answer = await fetch(asset.at);
  if (!answer.ok) throw new Error(`The site answered with ${answer.status}.`);
  return new Uint8Array(await answer.arrayBuffer());
}

const copyTo = (view: ChatView, asset: Asset) => async (path: string) =>
  asset.kind === "web" ? ChatFeed.saveBytes(await load(asset), path) : view.feed.saveAsset(asset.kind, asset.at, asset.index ?? null, path);

/** Asks where to, and saves a copy there. */
export const save = (view: ChatView, asset: Asset) => saveAs(fileName(asset), copyTo(view, asset));

/** Attaches it to the message that is written in the chat. */
export async function addToChat(view: ChatView, asset: Asset) {
  if (asset.kind === "web") await view.feed.attachBytes(await load(asset), fileName(asset));
  else await view.feed.attach(asset.kind, asset.at, asset.index ?? null, asset.name || (asset.media ? "Media" : "image.png"));
}

async function copyPicture(view: ChatView, asset: Asset) {
  const source = () => (asset.kind === "web" ? load(asset).then((bytes) => ChatFeed.pictureOf(bytes)) : view.feed.picture(asset.kind, asset.at, asset.index ?? null));
  await Clipboard.writeImage(await source());
  toast({ type: "success", title: "Image copied" });
}

export function mediaMenu(view: ChatView, asset: Asset): MenuEntry[] {
  const what = asset.media ?? "image";
  const inside = asset.kind === "file" ? relativePath(view.chat, asset.at) : null;
  const copyFile = asset.kind === "file" ? copyFileOf(view.chat, asset.at) : null;
  return [
    asset.kind === "file" && { label: "Copy full path", icon: "copy", onSelect: () => void fullPath(view.chat, asset.at).then((path) => copyReference(path, "Full path")) },
    asset.kind === "web" && isWebPage.test(asset.at) && { label: "Copy URL", icon: "copy", onSelect: () => void copyReference(asset.at, "URL") },
    inside !== null && { label: "Copy relative path", icon: "copy", onSelect: () => void copyReference(inside, "Relative path") },
    asset.kind === "file" && { label: "Open in file viewer", icon: "panel-right-open", onSelect: () => void openFile(view.chat, asset.at, { in: "panel" }) },
    asset.kind === "web" && isWebPage.test(asset.at) && { label: "Open original", icon: "external-link", onSelect: () => void openWeb(view, asset.at) },
    { label: `Save ${what}`, icon: "download", onSelect: () => void attempt(`Could not save ${what}`, save(view, asset)) },
    onPhone() && { label: `Share ${what}`, icon: "share-2", onSelect: () => void attempt(`Could not share ${what}`, shareAs(fileName(asset), copyTo(view, asset))) },
    !asset.media && { label: "Copy image", icon: "image", onSelect: () => void attempt("Could not copy image", copyPicture(view, asset)) },
    copyFile && { label: "Copy file", icon: "copy", onSelect: copyFile },
  ];
}
