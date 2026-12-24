// Writes ext/vanish-native/src/settings/licenses.json: the notices of everything Vanish ships.
// Run it after a dependency changed: node app/scripts/licenses.mjs <folder of nsh>
// scripts/package.mjs does so for every package.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const targets = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "aarch64-linux-android"];
const nsh = process.argv[2];
if (!nsh || !existsSync(join(nsh, "LICENSE-APACHE"))) {
  console.error("node app/scripts/licenses.mjs <folder of nsh, with its LICENSE-APACHE>");
  process.exit(2);
}

/** What the package `root` needs at run time on the systems Vanish runs on, without its own crates. */
function crates(manifest, root) {
  const args = ["metadata", "--format-version", "1", "--locked", "--manifest-path", manifest, ...targets.flatMap((target) => ["--filter-platform", target])];
  const data = JSON.parse(execFileSync("cargo", args, { maxBuffer: 1 << 30, encoding: "utf8" }));
  const packages = new Map(data.packages.map((entry) => [entry.id, entry]));
  const nodes = new Map(data.resolve.nodes.map((node) => [node.id, node]));
  const seen = new Set();
  const open = [data.packages.find((entry) => entry.name === root).id];
  while (open.length > 0) {
    const id = open.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const dependency of nodes.get(id).deps) if (dependency.dep_kinds.some((kind) => kind.kind === null)) open.push(dependency.pkg);
  }
  return [...seen].map((id) => packages.get(id)).filter((entry) => entry.source !== null);
}

const isNotice = (name) => /^(licen[cs]e|copying|notice|copyright|unlicense)/i.test(name) && !/\.(rs|toml|json|html)$/i.test(name);

function notice(folder) {
  const names = readdirSync(folder, { withFileTypes: true }).filter((file) => file.isFile() && isNotice(file.name)).map((file) => file.name).sort();
  return names.map((name) => readFileSync(join(folder, name), "utf8").replaceAll("\r\n", "\n").trim()).filter(Boolean).join("\n\n----\n\n");
}

const entries = new Map();
function add(part, { name, version, license, url, text }) {
  const key = `${name} ${version}`;
  const entry = entries.get(key) ?? { name, version, license, url, text, parts: [] };
  if (!entry.parts.includes(part)) entry.parts.push(part);
  entries.set(key, entry);
}
for (const [part, manifest, root] of [["app", "ext/vanish-native/Cargo.toml", "vanish-native"], ["server", "../rust/Cargo.toml", "vanish-server"]]) {
  for (const crate of crates(join(app, manifest), root)) {
    add(part, { name: crate.name, version: crate.version, license: crate.license ?? "See the notice", url: crate.repository ?? `https://crates.io/crates/${crate.name}`, text: notice(dirname(crate.manifest_path)) });
  }
}
add("app", { name: "Inter", version: "", license: "OFL-1.1", url: "https://github.com/rsms/inter", text: readFileSync(join(app, "assets/fonts/Inter-LICENSE.txt"), "utf8").trim() });
add("app", { name: "@pierre/trees", version: "1.0.0", license: "Apache-2.0", url: "https://www.npmjs.com/package/@pierre/trees", text: readFileSync(join(app, "src/ui/languages/LICENSE.txt"), "utf8").trim() });
// What the browser runs inside pages.
const embedded = (folder) => notice(join(app, "../rust/crates/vanish-preview/src", folder));
add("server", { name: "Playwright", version: "1.64.1", license: "Apache-2.0", url: "https://github.com/microsoft/playwright", text: embedded("playwright") });
add("server", { name: "react-grab", version: "0.1.44", license: "MIT", url: "https://github.com/aidenybai/react-grab", text: embedded("react-grab") });
add("app", { name: "Native Shell", version: "", license: "See the notice", url: "", text: notice(nsh) });
// Their own notices are longer than all others together and ship beside them.
const worker = join(app, "../rust/crates/vanish-claude/worker");
const beside = (path) => `The notice is beside the program, in server/claude/${path}.`;
const node = /VERSION = "v([\d.]+)"/.exec(readFileSync(join(worker, "ship.mjs"), "utf8"))[1];
add("server", { name: "Node.js", version: node, license: "MIT", url: "https://nodejs.org", text: beside("NODE-LICENSE") });
for (const [name, version] of Object.entries(JSON.parse(readFileSync(join(worker, "package.json"), "utf8")).dependencies)) {
  add("server", { name, version, license: "See the notice", url: `https://www.npmjs.com/package/${name}`, text: beside(`node_modules/${name}`) });
}

// Most crates share a handful of texts.
const texts = [];
const list = [...entries.values()].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()) || a.version.localeCompare(b.version));
const rows = list.map(({ name, version, license, url, parts, text }) => {
  const shown = text || `${name} is under ${license}. Its package holds no notice of its own.`;
  let at = texts.indexOf(shown);
  if (at < 0) at = texts.push(shown) - 1;
  return { name, version, license, url, parts, text: at };
});
const out = join(app, "ext/vanish-native/src/settings/licenses.json");
writeFileSync(out, `{"rows":[\n${rows.map((row) => JSON.stringify(row)).join(",\n")}\n],"texts":[\n${texts.map((text) => JSON.stringify(text)).join(",\n")}\n]}\n`);
console.log(`${rows.length} notices, ${texts.length} texts, ${rows.filter((row) => /holds no notice/.test(texts[row.text])).length} without a text`);
