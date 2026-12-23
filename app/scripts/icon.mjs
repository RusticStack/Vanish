// Adds lucide icons to src/ui/icons and rewrites src/ui/icons.ts, and makes the
// app icon assets/icon.svg from the Vanish mark (src/shell/brand/mark.ts).
//   node scripts/icon.mjs <name>...   add icons by their lucide.dev name
//   node scripts/icon.mjs             after deleting a file or changing the mark
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const dir = join(app, "src", "ui", "icons");
const version = "0.564.0";

// The web app's own lucide-react, when its packages are installed: no network.
function fromRepository(name) {
  const file = join(
    app, "..", "node_modules", ".pnpm", `lucide-react@${version}_react@19.3.0`,
    "node_modules", "lucide-react", "dist", "esm", "icons", `${name}.js`,
  );
  if (!existsSync(file)) return null;
  const source = readFileSync(file, "utf8");
  const match = source.match(/const __iconNode = (\[[\s\S]*?\]);\nconst /);
  if (!match) {
    // An alias file re-exports another icon.
    const alias = source.match(/from '\.\/([a-z0-9-]+)\.js'/);
    return alias ? fromRepository(alias[1]) : null;
  }
  const nodes = new Function(`return ${match[1]}`)();
  const body = nodes
    .map(([tag, attributes]) => {
      const list = Object.entries(attributes)
        .filter(([key]) => key !== "key")
        .map(([key, value]) => `${key}="${value}"`)
        .join(" ");
      return `<${tag} ${list}/>`;
    })
    .join("");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${body}</svg>\n`;
}

async function fromNetwork(name) {
  const response = await fetch(`https://unpkg.com/lucide-static@${version}/icons/${name}.svg`);
  if (!response.ok) return null;
  const svg = await response.text();
  return svg
    .replace(/<!--[\s\S]*?-->\s*/, "")
    .replace(/\s+class="[^"]*"/, "")
    .replace('stroke="currentColor"', 'stroke="#000"')
    .replace(/\s*\n\s*/g, " ");
}

mkdirSync(dir, { recursive: true });
let failed = false;
for (const name of process.argv.slice(2)) {
  if (!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(name)) {
    console.error(`not an icon name: ${name}`);
    failed = true;
    continue;
  }
  const svg = fromRepository(name) ?? (await fromNetwork(name));
  if (svg === null) {
    console.error(`lucide has no icon "${name}"`);
    failed = true;
    continue;
  }
  writeFileSync(join(dir, `${name}.svg`), svg);
}

const names = readdirSync(dir)
  .filter((file) => file.endsWith(".svg"))
  .map((file) => file.slice(0, -4))
  .sort();
const variable = (name) => `icon_${name.replaceAll("-", "_")}`;
writeFileSync(
  join(app, "src", "ui", "icons.ts"),
  [
    "// Written by scripts/icon.mjs. Do not edit.",
    ...names.map((name) => `import ${variable(name)} from "./icons/${name}.svg";`),
    "",
    "export const icons = {",
    ...names.map((name) => `  "${name}": ${variable(name)},`),
    "};",
    "",
    "export type IconName = keyof typeof icons;",
    "",
  ].join("\n"),
);
// The app icon: the mark in the paper color on a rust tile.
const source = readFileSync(join(app, "src", "shell", "brand", "mark.ts"), "utf8");
const mark = JSON.parse(source.match(/export const mark = (\{[\s\S]*?\n\}) as const;/)[1]);
const size = 1024;
const scale = (size * 0.58) / mark.height;
const dots = mark.dots.map(([x, y, r]) => `<circle cx="${x}" cy="${y}" r="${r}" fill="${mark.paper}"/>`).join("");
mkdirSync(join(app, "assets"), { recursive: true });
writeFileSync(
  join(app, "assets", "icon.svg"),
  `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 ${size} ${size}">` +
    `<defs><linearGradient id="tile" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${mark.tile[0]}"/><stop offset="1" stop-color="${mark.tile[1]}"/></linearGradient></defs>` +
    `<rect width="${size}" height="${size}" rx="${Math.round(size * 0.228)}" fill="url(#tile)"/>` +
    `<g transform="translate(${(size - mark.width * scale) / 2} ${(size - mark.height * scale) / 2}) scale(${scale})">` +
    `<path d="${mark.path}" fill="none" stroke="${mark.paper}" stroke-width="${mark.stroke}" stroke-linecap="round" stroke-linejoin="round"/>${dots}</g></svg>\n`,
);
console.log(`${names.length} icons`);
process.exit(failed ? 1 : 0);
