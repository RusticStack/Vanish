// Writes ext/vanish-native/src/settings/licenses.json: the notices of everything Vanish ships.
// Run it after a dependency changed:
//   node app/scripts/licenses.mjs <folder of nsh> <folder that vanish-claude/worker/ship.mjs made>
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const targets = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "aarch64-linux-android"];
const [nsh, claude] = process.argv.slice(2);
if (!existsSync(join(nsh ?? "", "LICENSE-APACHE")) || !existsSync(join(claude ?? "", "NODE-LICENSE"))) {
  console.error("usage: node app/scripts/licenses.mjs <folder of nsh> <folder that vanish-claude/worker/ship.mjs made>");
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

const isNotice = (name) => /^(licen[cs]e|copying|notice|copyright|unlicen[cs]e)/i.test(name) && !/\.(rs|toml|json|html)$/i.test(name);

function notice(folder) {
  const names = readdirSync(folder, { withFileTypes: true }).filter((file) => file.isFile() && isNotice(file.name)).map((file) => file.name).sort();
  return names.map((name) => readFileSync(join(folder, name), "utf8").replaceAll("\r\n", "\n").trim()).filter(Boolean).join("\n\n----\n\n");
}

const apache = notice(nsh);
const mit = (holder) => `MIT License

Copyright (c) ${holder}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`;

const bsd = (holder) => `Copyright (c) ${holder}

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;

const boost = `Boost Software License - Version 1.0 - August 17th, 2003

Permission is hereby granted, free of charge, to any person or organization obtaining a copy of the software and accompanying documentation covered by this license (the "Software") to use, reproduce, display, distribute, execute, and transmit the Software, and to prepare derivative works of the Software, and to permit third-parties to whom the Software is furnished to do so, all subject to the following:

The copyright notices in the Software and this entire statement, including the above license grant, this restriction and the following disclaimer, must be included in all copies of the Software, in whole or in part, and all derivative works of the Software, unless such copies or derivative works are solely in the form of machine-executable object code generated by a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT SHALL THE COPYRIGHT HOLDERS OR ANYONE DISTRIBUTING THE SOFTWARE BE LIABLE FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`;

/** The license of a crate that holds no text of its own. */
function standard({ name, authors, license }) {
  if (/Apache-2\.0/.test(license)) return apache;
  const holder = authors.map((author) => author.replace(/ <.*>$/, "")).join(", ") || `the authors of ${name}`;
  if (/MIT/.test(license)) return mit(holder);
  if (license === "BSD-2-Clause") return bsd(holder);
  if (license === "BSL-1.0") return boost;
  throw new Error(`${name} holds no text of its license (${license})`);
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
    add(part, { name: crate.name, version: crate.version, license: crate.license ?? "See the notice", url: crate.repository ?? `https://crates.io/crates/${crate.name}`, text: notice(dirname(crate.manifest_path)) || standard(crate) });
  }
}
add("app", { name: "Inter", version: "", license: "OFL-1.1", url: "https://github.com/rsms/inter", text: readFileSync(join(app, "assets/fonts/Inter-LICENSE.txt"), "utf8").trim() });
add("app", { name: "@pierre/trees", version: "1.0.0", license: "Apache-2.0", url: "https://www.npmjs.com/package/@pierre/trees", text: readFileSync(join(app, "src/ui/languages/LICENSE.txt"), "utf8").trim() });
// What the browser runs inside pages.
const embedded = (folder) => notice(join(app, "../rust/crates/vanish-preview/src", folder));
add("server", { name: "Playwright", version: "1.64.1", license: "Apache-2.0", url: "https://github.com/microsoft/playwright", text: embedded("playwright") });
add("server", { name: "react-grab", version: "0.1.44", license: "MIT", url: "https://github.com/aidenybai/react-grab", text: embedded("react-grab") });
// What runs on a phone while its screen is shown.
add("server", { name: "scrcpy", version: "5.2", license: "Apache-2.0", url: "https://github.com/Genymobile/scrcpy", text: notice(join(app, "../rust/crates/vanish-device/src/scrcpy")) });
add("app", { name: "Native Shell", version: "", license: "Apache-2.0", url: "https://github.com/longbridge/nsh", text: apache });
add("app", { name: "DirectX Shader Compiler", version: "", license: "See the notice", url: "https://github.com/microsoft/DirectXShaderCompiler", text: readdirSync(join(nsh, "runtime/windows")).filter((name) => name.startsWith("dxcompiler.LICENSE")).sort().map((name) => readFileSync(join(nsh, "runtime/windows", name), "utf8").replaceAll("\r\n", "\n").trim()).join("\n\n----\n\n") });

// Vanish began as a port of T3 Code, whose license asks that its text goes along.
const original = { name: "T3 Code", version: "", license: "MIT", url: "https://github.com/pingdotgg/t3code", text: readFileSync(join(app, "../LICENSE"), "utf8").replaceAll("\r\n", "\n").trim() };
add("app", original);
add("server", original);
add("app", { name: "Lucide", version: "0.564.0", license: "ISC AND MIT", url: "https://github.com/lucide-icons/lucide", text: readFileSync(join(app, "src/ui/icons/LICENSE.txt"), "utf8").trim() });
for (const [sound, number, event] of [["Notification Sound 1", 750607, "a finished turn"], ["Notification Sound 3", 750609, "a question"]]) {
  const url = `https://freesound.org/people/deadrobotmusic/sounds/${number}/`;
  add("app", { name: `${sound} by deadrobotmusic`, version: "", license: "CC0-1.0", url, text: `The sound of ${event} is made from ${sound} by deadrobotmusic:\n${url}\n\nThe original is dedicated to the public domain under CC0 1.0 Universal.` });
}

// The Claude worker: Node and Anthropic's SDK. Only a few of the packages in the lock file ship.
const node = readFileSync(join(app, "../rust/crates/vanish-claude/worker/ship.mjs"), "utf8").match(/const VERSION = "v(.+)";/)[1];
add("server", { name: "Node.js", version: node, license: "See the notice", url: "https://github.com/nodejs/node", text: readFileSync(join(claude, "NODE-LICENSE"), "utf8").replaceAll("\r\n", "\n").trim() });
const lock = JSON.parse(readFileSync(join(claude, "package-lock.json"), "utf8"));
for (const [place, { version, license }] of Object.entries(lock.packages)) {
  const folder = join(claude, place);
  if (!place || !existsSync(folder)) continue;
  const name = place.slice(place.lastIndexOf("node_modules/") + "node_modules/".length);
  add("server", { name, version, license: /SEE LICEN[CS]E/i.test(license) ? "See the notice" : license, url: `https://www.npmjs.com/package/${name}`, text: notice(folder) });
}

// Most crates share a handful of texts.
const texts = [];
const list = [...entries.values()].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()) || a.version.localeCompare(b.version));
const rows = list.map(({ name, version, license, url, parts, text }) => {
  if (!text) throw new Error(`${name} has no notice`);
  let at = texts.indexOf(text);
  if (at < 0) at = texts.push(text) - 1;
  return { name, version, license, url, parts, text: at };
});
const out = join(app, "ext/vanish-native/src/settings/licenses.json");
writeFileSync(out, `{"rows":[\n${rows.map((row) => JSON.stringify(row)).join(",\n")}\n],"texts":[\n${texts.map((text) => JSON.stringify(text)).join(",\n")}\n]}\n`);
console.log(`${rows.length} notices, ${texts.length} texts`);
