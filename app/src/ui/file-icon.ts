import type { IconName } from "./icon";

const kinds: [IconName, string][] = [
  ["file-code", "ts tsx js jsx mjs cjs mts cts rs go py rb java kt kts swift c h cc cpp cxx hpp cs php lua zig dart scala ex exs erl clj hs ml sh bash zsh fish ps1 bat cmd sql vue svelte astro css scss sass less html htm xml wgsl glsl hlsl gradle nix"],
  ["file-json", "json jsonc json5 jsonl yaml yml toml ini conf env lock"],
  ["file-text", "md mdx markdown mdown mkd txt rst adoc log"],
  ["table-2", "csv tsv xlsx"],
  ["file-image", "apng avif bmp gif ico heic heif jfif jpeg jpg png svg tif tiff webp"],
  ["file-archive", "zip jar tar gz tgz 7z rar dmg"],
  ["database", "sqlite sqlite3 db"],
  ["music", "mp3 wav ogg oga flac aac m4a opus aiff weba"],
  ["film", "avi m2ts m4v mkv mov mp4 ogv webm"],
  ["type", "ttf otf woff woff2"],
];
const byEnding = new Map(kinds.flatMap(([icon, endings]) => endings.split(" ").map((ending) => [ending, icon] as const)));

/** The icon of a file, by its name. */
export function fileIcon(path: string): IconName {
  const name = path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1).toLowerCase();
  return byEnding.get(name.slice(name.lastIndexOf(".") + 1)) ?? "file";
}
