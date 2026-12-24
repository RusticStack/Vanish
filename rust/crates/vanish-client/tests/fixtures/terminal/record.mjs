// Records what the web app's terminal shows. Needs a checkout with the TypeScript packages installed.
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const here = import.meta.dirname;
const source = join(resolve(process.argv[2]), "packages/terminal-ghostty/src");

registerHooks({
  resolve(specifier, context, next) {
    if (!specifier.includes(".wasm?url")) {
      // The sources leave out the extension, as bundlers allow.
      const bare = /^\.{1,2}\//.test(specifier) && !/\.\w+$/.test(specifier);
      return next(bare ? `${specifier}.ts` : specifier, context);
    }
    const url = new URL(specifier.split("?")[0], context.parentURL).href;
    return {
      url: "data:text/javascript," + encodeURIComponent(`export default ${JSON.stringify(url)}`),
      shortCircuit: true,
    };
  },
});
const fetched = globalThis.fetch;
globalThis.fetch = (url, options) =>
  String(url).startsWith("file:")
    ? Promise.resolve(new Response(readFileSync(new URL(url))))
    : fetched(url, options);

const { GhosttyTerminalCore } = await import(pathToFileURL(join(source, "core.ts")).href);
const { extractTerminalLinks } = await import(pathToFileURL(join(source, "links.ts")).href);

const color = { r: 0, g: 0, b: 0 };
const theme = {
  foreground: color,
  background: color,
  cursor: color,
  palette: Array.from({ length: 256 }, () => color),
};

const sizes = JSON.parse(readFileSync(join(here, "sizes.json"), "utf8"));
const screens = [];
for (const file of readdirSync(here).filter((name) => name.endsWith(".bin")).sort()) {
  const name = file.slice(0, -4);
  const bytes = readFileSync(join(here, file));
  const [cols, rows] = sizes[name];
  for (const resized of [null, [cols - 23, rows - 5], [cols + 31, rows + 7]]) {
    if (resized && resized[0] < 2) continue;
    const core = await GhosttyTerminalCore.create(cols, rows, 8, 16, theme, () => {});
    core.write(new Uint8Array(bytes));
    if (resized) core.resize(resized[0], resized[1], 8, 16);
    core.selectAll();
    const text = core
      .selectionText()
      .split("\n")
      .map((line) => line.trimEnd())
      .join("\n")
      .trimEnd();
    screens.push({ name, cols, rows, resized, text });
    core.dispose();
  }
}
writeFileSync(join(here, "screens.json"), JSON.stringify(screens, null, 1) + "\n");

const lines = readFileSync(join(here, "lines.txt"), "utf8").trimEnd().split("\n");
const bytes = (line, index) => Buffer.byteLength(line.slice(0, index));
const links = lines.map((line) => ({
  line,
  links: extractTerminalLinks(line).map((link) => ({
    url: link.kind === "url",
    text: link.text,
    start: bytes(line, link.start),
    end: bytes(line, link.end),
  })),
}));
writeFileSync(join(here, "links.json"), JSON.stringify(links, null, 1) + "\n");
