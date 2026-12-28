// Makes a release of Vanish, for whoever publishes it:
//   node app/scripts/release.mjs [--out <folder>] [--linux <folder>] [--previous <folder>]
// It checks the tree, makes the packages of all systems, writes what is new and every checksum,
// and shows the result. Nothing leaves this computer.
//   node app/scripts/release.mjs --publish [--out <folder>]
// puts exactly that on GitHub with gh, first as a draft, and shows it once GitHub has every file as
// it is here. --draft in place of --publish leaves it hidden.
// .github/workflows/release.yml does all of it on GitHub up to the draft. It asks --check first,
// which only looks for what would stop a release, and tries itself with --any-key, which takes an APK
// that no phone takes as an update, and therefore publishes nothing.
//
// A package that is there already and was made from this commit is taken as it is. What is new
// stands in CHANGES.md in the folder and may be edited before publishing: run the script again.
// The variables are those of package.mjs; ANDROID_KEYSTORE names the release key of Android and
// VANISH_UPDATE_KEY the key that signs what the apps believe about a release (made once with
// `nsh keygen`; without the variable: Vanish-keys/vanish-update.secret beside this checkout). Every
// app only takes updates signed with it, so it must neither be lost nor get into a checkout. The Linux
// package and the servers for Linux computers are made in the distribution of WSL that VANISH_WSL
// names, on its own disk. Or put the package into the folder yourself and name the folder of
// rust/scripts/build-linux.sh with --linux.
import { execFileSync, spawnSync } from "node:child_process";
import { createPublicKey, verify } from "node:crypto";
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { checkDeployments, checksum, packages as packageNames } from "./release-files.mjs";
import { version as readVersion } from "./version.mjs";

const REPOSITORY = "RusticStack/Vanish";
const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const root = join(app, "..");
const { values } = parseArgs({
  options: {
    out: { type: "string" },
    linux: { type: "string" },
    previous: { type: "string" },
    publish: { type: "boolean", default: false },
    draft: { type: "boolean", default: false },
    check: { type: "boolean", default: false },
    "any-key": { type: "boolean", default: false },
  },
});
const upload = values.publish || values.draft;

const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 }).trim();
const run = (program, args, cwd = app) => execFileSync(program, args, { cwd, stdio: "inherit" });
function stop(message) {
  console.error(message);
  process.exit(1);
}
if (upload && values["any-key"]) stop("An APK with any key is only for a try.");

const { version, build } = readVersion();
const { id, updater } = JSON.parse(readFileSync(join(app, "nsh.json"), "utf8"));
const updateKey = resolve(process.env.VANISH_UPDATE_KEY ?? join(root, "../Vanish-keys/vanish-update.secret"));
// The tags v… are from before Vanish.
const tag = `vanish-${version}`;
const commit = git("rev-parse", "HEAD");
const out = resolve(values.out ?? join(app, ".nsh/release"), version);
const { offline, compact, servers, android } = packageNames("Vanish", version);
const linuxFiles = [offline.linux, compact.linux, ...Object.values(servers)];
const windowsFiles = [offline.setup, offline.windows, compact.setup, compact.windows];
const packagesToShip = [...windowsFiles, ...linuxFiles, android];
const baseUrl = `https://github.com/${REPOSITORY}/releases/download/${tag}`;
// A server manifest must never pass for an app update, even with a valid signature.
const releases = [
  { file: "latest.json", name: "Vanish", id, platforms: { "windows-x86_64": offline.windows, "linux-x86_64": offline.linux, "android-aarch64": android } },
  { file: "desktop.json", name: "VanishDesktop", id, platforms: { "windows-x86_64": compact.windows, "linux-x86_64": compact.linux } },
  { file: "servers.json", name: "VanishServer", id: `${id}.server`, platforms: { "linux-x86_64": servers["linux-x64"], "linux-aarch64": servers["linux-arm64"] } },
];
const at = (name) => join(out, name);
const missing = (...wanted) => wanted.some((name) => !existsSync(at(name)));
const changes = at("CHANGES.md");
const madeFrom = at("commit.txt");

/** What is wrong with the tree, all of it at once. */
function problems() {
  const found = [];
  const changed = git("status", "--porcelain");
  if (changed) found.push(`The tree has changes that are in no commit:\n${changed.split("\n").slice(0, 10).join("\n")}`);
  const tags = git("tag", "--list", "vanish-*", "--sort=-v:refname").split("\n").filter(Boolean);
  if (tags.includes(tag) && git("rev-parse", `${tag}^{commit}`) !== commit) found.push(`${tag} is there already, for another commit. A new version: node app/scripts/version.mjs <version>`);
  const newest = tags.find((name) => name !== tag)?.slice("vanish-".length);
  if (newest && newest.localeCompare(version, "en", { numeric: true }) > 0) found.push(`${version} is older than ${newest}, which is out already, so nobody would get it.`);
  if (/^wip/i.test(git("log", "-1", "--format=%s"))) found.push("The last commit is unfinished work (wip).");
  if (values.check) return found;
  if (!process.env.ANDROID_KEYSTORE && missing(android)) found.push("ANDROID_KEYSTORE does not name the release key.");
  if (!upload && !existsSync(updateKey)) found.push(`The key that signs updates is not there: ${updateKey}. VANISH_UPDATE_KEY names it.`);
  if (process.platform !== "win32" && missing(...packagesToShip)) found.push("The packages are made on Windows.");
  return found;
}

/** Android takes an update only with the key of the app it replaces. This is that key's certificate. */
const CERTIFICATE = "6fbc6d584c546c4b51a6a5e8d85cfa075631cfbad44b3400179eee2c4bf945ce";
function checkKey(apk) {
  const tools = join(process.env.ANDROID_HOME ?? "", "build-tools");
  const newest = existsSync(tools) && readdirSync(tools).sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1);
  if (!newest) stop("ANDROID_HOME names no Android SDK with build-tools, so the key of the APK cannot be checked.");
  const java = join(process.env.JAVA_HOME ?? "", "bin/java");
  const said = spawnSync(java, ["-jar", join(tools, newest, "lib/apksigner.jar"), "verify", "--print-certs", apk], { encoding: "utf8" });
  if (said.status !== 0) stop(`The APK is not signed right:\n${said.stderr}${said.error ?? ""}`);
  const keys = [...said.stdout.matchAll(/certificate SHA-256 digest: ([0-9a-f]{64})/g)].map((match) => match[1]);
  if (keys.length === 0 || keys.some((key) => key !== CERTIFICATE)) (values["any-key"] ? console.warn : stop)(`The APK has another key than the release key, so no phone would take it as an update. ANDROID_KEYSTORE must name the release key.\n${said.stdout}`);
}

/** Runs a line of bash in WSL, with files of this computer as what it reads and writes. */
function onLinux(line, { from, to } = {}) {
  const distribution = process.env.VANISH_WSL;
  if (!distribution) stop(`VANISH_WSL names no distribution of WSL. Without one, make the Linux archives with package.mjs, put them into ${out}, and name the finished servers with --linux.`);
  const files = [from && openSync(from, "r"), to && openSync(to, "w")];
  try {
    const { status, error } = spawnSync("wsl.exe", ["-d", distribution, "--exec", "bash", "-lc", line], { stdio: [files[0] ?? "ignore", files[1] ?? "inherit", "inherit"] });
    if (status !== 0) {
      if (to) rmSync(to, { force: true });
      stop(`In ${distribution} this failed${error ? ` (${error.message})` : ""}:\n${line}`);
    }
  } finally {
    for (const file of files) if (file) closeSync(file);
  }
}

/** The package for Linux; gives the folder with the servers that the Windows package carries too. */
function linuxPackage() {
  const servers = at("linux");
  const supplied = values.linux ? resolve(values.linux) : servers;
  if (!missing(...linuxFiles) && existsSync(supplied)) return supplied;
  const source = at("source.tar");
  git("archive", "--format=tar", `--output=${source}`, "HEAD", "app", "rust", "skills", "LICENSE", ".cargo", "rust-toolchain.toml");
  onLinux("rm -rf ~/vanish-release/src ~/vanish-release/out && mkdir -p ~/vanish-release/src && tar -x -C ~/vanish-release/src", { from: source });
  rmSync(source);
  onLinux("cd ~/vanish-release && CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-3} CARGO_TARGET_DIR=$HOME/vanish-release/target nice node src/app/scripts/package.mjs linux --out $HOME/vanish-release/out");
  for (const file of linuxFiles) onLinux(`cat ~/vanish-release/out/${file}`, { to: at(file) });
  // When WSL remade the Linux archives, the Windows desktop must pin the files of that build.
  if (missing(...windowsFiles)) {
    const packed = at("linux.tar");
    onLinux("tar -c -C ~/vanish-release/target/parts/linux --exclude=claude .", { to: packed });
    mkdirSync(servers, { recursive: true });
    run(join(process.env.SystemRoot, "System32/tar.exe"), ["-x", "-f", packed, "-C", servers]);
    rmSync(packed);
  }
  return servers;
}

function packages() {
  const script = join(app, "scripts/package.mjs");
  if (missing(...linuxFiles, ...windowsFiles)) {
    const servers = linuxPackage();
    if (missing(...windowsFiles)) run(process.execPath, [script, "windows", "--out", out, "--linux", servers]);
  }
  if (missing(android)) run(process.execPath, [script, "android", "--out", out]);
  for (const name of packagesToShip) if (missing(name)) stop(`${at(name)} was not made.`);
}

/** From the subjects of the commits since the last release. Whoever publishes edits it. */
function whatIsNew() {
  if (existsSync(changes)) return;
  const last = git("tag", "--list", "vanish-*", "--sort=-v:refname").split("\n").find((name) => name && name !== tag);
  const headings = { feat: "New", fix: "Fixed", perf: "Faster" };
  const found = { New: [], Fixed: [], Faster: [] };
  for (const subject of last ? git("log", "--no-merges", "--format=%s", `${last}..HEAD`).split("\n") : []) {
    const heading = subject.replace(/(?: \[(?:measure|startup|pack)\])+$/, "");
    const [, kind, text] = /^(feat|fix|perf)(?:\([^)]*\))?!?: (.+)$/.exec(heading) ?? [];
    if (kind) found[headings[kind]].push(`- ${text[0].toUpperCase()}${text.slice(1)}`);
  }
  const parts = Object.entries(found).filter(([, lines]) => lines.length > 0).map(([heading, lines]) => `## ${heading}\n${lines.join("\n")}`);
  writeFileSync(changes, `${parts.join("\n\n") || (last ? "- Small improvements" : "- The first version")}\n`);
}

function manifest({ file, name, id, platforms }) {
  const before = values.previous && name !== "VanishServer" ? readdirSync(values.previous)
    .filter((entry) => entry.startsWith(`${name}-`) && /-(windows|linux)-x86_64\.(zip|tar\.gz)$/.test(entry))
    .flatMap((entry) => ["--previous", join(resolve(values.previous), entry)]) : [];
  // nsh takes the version from the nsh.json of the folder it runs in, and ours leaves it to rust/Cargo.toml.
  const folder = at("manifest");
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, "nsh.json"), JSON.stringify({ ...JSON.parse(readFileSync(join(app, "nsh.json"), "utf8")), name, id, version, build }, null, 2));
  // Only looked for, never read.
  writeFileSync(join(folder, "App.tsx"), "");
  try {
    run(process.env.NSH ?? "nsh", [
      "update-manifest", ...Object.values(platforms).map(at),
      "--key", updateKey, "--notes", changes, "--base-url", baseUrl, "--out", folder, ...before,
    ], folder);
    for (const extension of ["", ".sig"]) renameSync(join(folder, `latest.json${extension}`), at(`${file}${extension}`));
    for (const patch of readdirSync(folder).filter((entry) => entry.endsWith(".patch"))) renameSync(join(folder, patch), at(patch));
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

/** The check of the installed apps, with the key they carry: they refuse everything else. */
function checkManifest({ file, id, platforms }, sums) {
  const manifest = readFileSync(at(file));
  const key = createPublicKey({ format: "jwk", key: { kty: "OKP", crv: "Ed25519", x: Buffer.from(updater.publicKey, "base64").toString("base64url") } });
  const signature = Buffer.from(readFileSync(at(`${file}.sig`), "utf8"), "base64");
  if (!verify(null, Buffer.concat([Buffer.from("nsh-updater-manifest\0"), manifest]), key, signature)) stop(`${file} is not signed with the key in app/nsh.json.`);
  const told = JSON.parse(manifest);
  if (told.id !== id || told.version !== version) stop(`${file} is about ${told.id} ${told.version}, not about ${id} ${version}.`);
  for (const [platform, expected] of Object.entries(platforms)) {
    const asset = told.platforms[platform];
    if (asset?.url !== `${baseUrl}/${expected}` || asset.sha256 !== sums.get(expected) || asset.size !== statSync(at(expected)).size) {
      stop(`${file} does not describe ${expected} as it is here.`);
    }
  }
  return told;
}

const wrong = problems();
if (wrong.length > 0) stop(wrong.join("\n\n"));
if (values.check) {
  console.log(`Vanish ${version} can be released from commit ${commit.slice(0, 10)}.`);
  process.exit(0);
}
mkdirSync(out, { recursive: true });
if (existsSync(madeFrom) && readFileSync(madeFrom, "utf8").trim() !== commit) stop(`${out} was made from another commit. Delete it, or name another folder with --out.`);
writeFileSync(madeFrom, `${commit}\n`);

if (!upload) packages();
try {
  await checkDeployments(out, version);
} catch (error) {
  stop(error.message);
}
if (!upload) {
  checkKey(at(android));
  whatIsNew();
  for (const file of readdirSync(out)) if (file.endsWith(".patch")) rmSync(at(file));
  for (const release of releases) manifest(release);
}
const patches = readdirSync(out).filter((file) => file.endsWith(".patch"));
const files = [...packagesToShip, ...releases.flatMap(({ file }) => [file, `${file}.sig`]), ...patches];
for (const file of files) if (missing(file)) stop(`${at(file)} is missing. Run this without --publish first.`);
const sums = new Map();
for (const file of files) sums.set(file, await checksum(at(file)));
const signed = releases.map((release) => checkManifest(release, sums));
const pending = new Set(patches);
for (const manifest of signed) {
  for (const asset of Object.values(manifest.platforms)) {
    for (const patch of asset.deltas ?? []) {
      const file = basename(patch.url);
      if (patch.url !== `${baseUrl}/${file}` || !pending.delete(file) || patch.sha256 !== sums.get(file) || patch.size !== statSync(at(file)).size) {
        stop(`${file} is missing or changed after signing. Run this without --publish again.`);
      }
    }
  }
}
if (pending.size) stop(`Unsigned patch files: ${Array.from(pending).join(", ")}.`);
writeFileSync(at("SHA256SUMS"), files.map((file) => `${sums.get(file)}  ${file}\n`).join(""));

console.log(`\nVanish ${version}, commit ${commit.slice(0, 10)}, in ${out}:`);
for (const file of files) console.log(`${(statSync(at(file)).size / 1e6).toFixed(1).padStart(7)} MB  ${sums.get(file).slice(0, 12)}…  ${file}`);
console.log(`\n${readFileSync(changes, "utf8")}`);
if (!upload) {
  console.log(`Nothing was published. Read CHANGES.md, try the packages, and then:\n  node app/scripts/release.mjs --publish${values.out ? ` --out ${values.out}` : ""}`);
  process.exit(0);
}

const gh = (...args) => execFileSync("gh", args, { encoding: "utf8" });
gh("api", `repos/${REPOSITORY}/commits/${commit}`, "--silent");
run("gh", ["release", "create", tag, "--repo", REPOSITORY, "--target", commit, "--title", `Vanish ${version}`, "--notes-file", changes, "--draft", ...[...files, "SHA256SUMS"].map(at)]);
const { assets } = JSON.parse(gh("release", "view", tag, "--repo", REPOSITORY, "--json", "assets"));
const bad = files.filter((file) => assets.find((asset) => asset.name === basename(file))?.digest !== `sha256:${sums.get(file)}`);
if (bad.length > 0) stop(`GitHub has these files not as they are here: ${bad.join(", ")}. The draft ${tag} stays hidden; delete it and start again.`);
const show = ["release", "edit", tag, "--repo", REPOSITORY, "--draft=false", "--latest"];
if (values.draft) console.log(`The draft ${tag} is on GitHub, and nobody else sees it. To publish it:\n  gh ${show.join(" ")}`);
else {
  run("gh", show);
  console.log(`Published: https://github.com/${REPOSITORY}/releases/tag/${tag}`);
}
