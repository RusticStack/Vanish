/** The path a `file:` address names. */
export function pathOf(uri: string): string {
  const path = decodeURIComponent(uri.replace(/^file:\/\//, ""));
  return /^\/[A-Za-z]:/.test(path) ? path.slice(1) : path;
}
