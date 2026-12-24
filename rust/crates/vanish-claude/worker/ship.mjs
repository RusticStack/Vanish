// Makes the folder that ships beside the server program: the official Node.js binary and this
// worker with Anthropic's SDK, both unchanged.
//   node ship.mjs <win-x64|linux-x64|linux-arm64> <new folder>
// The folder must be named `claude` in the package (`WorkerConfig::installed` looks for it).
import { execSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { gunzipSync } from "node:zlib";

// From https://nodejs.org/dist/v24.24.0/SHASUMS256.txt; a new version needs all of them.
const VERSION = "v24.24.0";
const NODE = {
  "win-x64": {
    file: "win-x64/node.exe",
    sha256: "48d1892809ac34d21aed7b21b3fbf6d6a4273b34a6637215e02f2d8fcefcb38e",
  },
  "linux-x64": {
    file: `node-${VERSION}-linux-x64.tar.gz`,
    sha256: "dde10a3a9dc4b3a942ecd0aef322dd9ed3ad869eebe7988cfba8101efd6ea937",
  },
  "linux-arm64": {
    file: `node-${VERSION}-linux-arm64.tar.gz`,
    sha256: "b6f6681e3560e4d61ffbcd6686e25640624276f4b6b28015647bbeee0fb9a5a8",
  },
};
const LICENSE = "0d3371e921ea91519c5fb046f169eb2fb3ac3a9cee53d06a7e87604425dc491b";

async function download(url, sha256) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: ${response.status}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  const actual = createHash("sha256").update(bytes).digest("hex");
  if (actual !== sha256) throw new Error(`${url} has the SHA-256 ${actual}, not ${sha256}`);
  return bytes;
}

// `tar` differs between systems, and one file is all that is wanted.
function fromTar(tar, name) {
  const text = (at, length) => tar.toString("latin1", at, at + length).split("\0")[0];
  for (let at = 0; at + 512 <= tar.length; ) {
    const size = Number.parseInt(text(at + 124, 12), 8) || 0;
    if (text(at, 100) === name) return tar.subarray(at + 512, at + 512 + size);
    at += 512 + Math.ceil(size / 512) * 512;
  }
  throw new Error(`${name} is not in the archive`);
}

const [target, given] = process.argv.slice(2);
const node = NODE[target];
if (!node || !given) {
  console.error(`usage: node ship.mjs <${Object.keys(NODE).join("|")}> <new folder>`);
  process.exit(2);
}
const folder = resolve(given);
const [binary, license] = await Promise.all([
  download(`https://nodejs.org/dist/${VERSION}/${node.file}`, node.sha256),
  download(`https://raw.githubusercontent.com/nodejs/node/${VERSION}/LICENSE`, LICENSE),
]);

// Fails when the folder is there already: nothing in it is ever replaced.
mkdirSync(resolve(folder, ".."), { recursive: true });
mkdirSync(folder);
const program = join(folder, target === "win-x64" ? "node.exe" : "node");
writeFileSync(
  program,
  target === "win-x64"
    ? binary
    : fromTar(gunzipSync(binary), `node-${VERSION}-${target}/bin/node`),
  { mode: 0o755 },
);
writeFileSync(join(folder, "NODE-LICENSE"), license);
for (const file of ["worker.mjs", "package.json", "package-lock.json", ".npmrc"]) {
  copyFileSync(new URL(file, import.meta.url), join(folder, file));
}
execSync("npm ci --ignore-scripts --no-audit --no-fund", { cwd: folder, stdio: "inherit" });
rmSync(join(folder, ".npmrc"));

const here = `${process.platform === "win32" ? "win" : process.platform}-${process.arch}`;
if (target === here) {
  // Without input the worker loads the SDK and ends.
  const run = spawnSync(program, [join(folder, "worker.mjs")], { input: "", encoding: "utf8" });
  if (run.status !== 0) throw new Error(`the worker does not start: ${run.stderr || run.error}`);
}
console.log(`${folder}: Node ${VERSION} for ${target}${target === here ? ", starts" : ", not started here"}`);
