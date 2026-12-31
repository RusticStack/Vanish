// Paths as the server writes them: with "/", relative to the folder a chat works in, or absolute.

export const isAbsolute = (path: string) => /^([a-z]:[\\/]|[\\/]|~[\\/])/i.test(path);

export const fileName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

/** The folder of a file, "" at the top. */
export const parentOf = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf("/")));

/** `path` from the folder, or unchanged when it is not inside. */
export function insideOf(folder: string, path: string) {
  const plain = (text: string) => text.replaceAll("\\", "/");
  const from = `${plain(folder).replace(/\/$/, "")}/`;
  const whole = plain(path);
  const windows = /^[a-z]:/i.test(folder);
  const same = windows ? whole.toLowerCase().startsWith(from.toLowerCase()) : whole.startsWith(from);
  return same ? whole.slice(from.length) : path;
}

/** The whole path, written as its machine writes it. */
export function wholePath(folder: string, path: string) {
  const whole = isAbsolute(path) ? path : `${folder.replace(/[\\/]$/, "")}/${path}`;
  return /^[a-z]:/i.test(whole) ? whole.replaceAll("/", "\\") : whole;
}

/** A link in a document, from the folder: "../a.md" in "docs/b.md" is "a.md". Null for one that leaves the folder or is no path. */
export function linkedFrom(document: string, link: string): string | null {
  if (/^[a-z][a-z0-9+.-]*:/i.test(link) && !/^[a-z]:[\\/]/i.test(link)) return null;
  let target: string;
  try {
    target = decodeURIComponent(link.replace(/[?#].*$/, ""));
  } catch {
    target = link.replace(/[?#].*$/, "");
  }
  if (target === "" || isAbsolute(target)) return target || null;
  const parts = parentOf(document).split("/").filter(Boolean);
  for (const part of target.replaceAll("\\", "/").split("/")) {
    if (part === "" || part === ".") continue;
    if (part !== "..") parts.push(part);
    else if (parts.pop() === undefined) return null;
  }
  return parts.join("/");
}

/** The line a link names: "a.ts:12", "a.ts:12:4", "a.ts#L12-L20". */
export function placeIn(url: string): { link: string; place: { line?: number; endLine?: number; column?: number } } {
  const hash = /^(.*)#L(\d+)(?:C(\d+))?(?:-L?(\d+))?$/i.exec(url);
  if (hash) return { link: hash[1]!, place: { line: Number(hash[2]), column: hash[3] ? Number(hash[3]) : undefined, endLine: hash[4] ? Number(hash[4]) : undefined } };
  const colon = /^(.*?[^:\\/]):(\d+)(?::(\d+))?$/.exec(url);
  if (colon) return { link: colon[1]!, place: { line: Number(colon[2]), column: colon[3] ? Number(colon[3]) : undefined } };
  return { link: url, place: {} };
}

/** "1 row", "1,200 rows". */
export const counted = (count: number, one: string, many = `${one}s`) => `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;

/** "0:07", "1:02:30". */
export function clockText(seconds: number) {
  const two = (value: number) => String(value).padStart(2, "0");
  const whole = Math.floor(seconds);
  const minutes = Math.floor(whole / 60);
  return minutes < 60 ? `${minutes}:${two(whole % 60)}` : `${Math.floor(minutes / 60)}:${two(minutes % 60)}:${two(whole % 60)}`;
}

/** "480 bytes", "4.8 KB", "12 MB". */
export function sizeText(bytes: number) {
  if (bytes < 1000) return `${bytes} ${bytes === 1 ? "byte" : "bytes"}`;
  let value = bytes;
  for (const unit of ["KB", "MB", "GB"]) {
    value /= 1000;
    if (value < 999.5 || unit === "GB") return `${value < 9.95 ? value.toFixed(1) : Math.round(value)} ${unit}`;
  }
  return "";
}

export const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));
