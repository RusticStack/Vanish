// Makes the folder that ships beside the server program: the official Node.js binary and this
// worker with Anthropic's SDK, both unchanged.
//   node ship.mjs <win-x64|linux-x64|linux-arm64> <new folder> [archive]
// The folder must be named `claude` in the package (`WorkerConfig::installed` looks for it). The
// archive is the same as `claude.tar.zst` for a computer reached over SSH (`runtime.rs` unpacks
// it). STRIP names a program like `rust-objcopy` that takes the debug names from the Node.js of
// Linux, a seventh of it.
import { execFileSync, execSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { constants, gunzipSync, zstdCompressSync } from "node:zlib";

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

// The same bytes for the same content, so that the hash of an archive says whether it is new.
function toTar(folder) {
  const parts = [];
  const add = (path) => {
    const from = join(folder, path);
    if (statSync(from).isDirectory()) {
      for (const name of readdirSync(from).sort()) add(path ? `${path}/${name}` : name);
      return;
    }
    if (Buffer.byteLength(path) > 100) throw new Error(`${path} is too long for the archive`);
    const content = readFileSync(from);
    const header = Buffer.alloc(512);
    const octal = (value, at, length) =>
      header.write(`${value.toString(8).padStart(length - 1, "0")}\0`, at, "latin1");
    header.write(path, 0, "utf8");
    octal(path === "node" ? 0o755 : 0o644, 100, 8);
    octal(0, 108, 8);
    octal(0, 116, 8);
    octal(content.length, 124, 12);
    octal(0, 136, 12);
    header.write("        0", 148, "latin1");
    header.write("ustar\x0000", 257, "latin1");
    octal(header.reduce((sum, byte) => sum + byte, 0), 148, 7);
    parts.push(header, content, Buffer.alloc((512 - (content.length % 512)) % 512));
  };
  add("");
  return Buffer.concat([...parts, Buffer.alloc(1024)]);
}

const [target, given, archive] = process.argv.slice(2);
const node = NODE[target];
if (!node || !given) {
  console.error(`usage: node ship.mjs <${Object.keys(NODE).join("|")}> <new folder> [archive]`);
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
if (process.env.STRIP && target !== "win-x64") {
  execFileSync(process.env.STRIP, ["--strip-all", program], { stdio: "inherit" });
}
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
if (archive) {
  const params = {
    // 22 takes minutes for one percent less.
    [constants.ZSTD_c_compressionLevel]: 19,
    // What unpacking takes in memory: 64 MB.
    [constants.ZSTD_c_windowLog]: 26,
    [constants.ZSTD_c_enableLongDistanceMatching]: 1,
  };
  const packed = zstdCompressSync(toTar(folder), { params });
  writeFileSync(archive, packed);
  console.log(`${archive}: ${(packed.length / 1e6).toFixed(1)} MB`);
}
console.log(`${folder}: Node ${VERSION} for ${target}${target === here ? ", starts" : ", not started here"}`);
