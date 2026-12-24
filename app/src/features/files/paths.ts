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
