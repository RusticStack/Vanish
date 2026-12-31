// Makes everything one system needs, from a clean checkout:
//   node app/scripts/package.mjs windows|linux|android [--out <folder>] [--linux <folder>] [--trial] [--play]
//                                                      [--part app|server | --finish]
// Windows gets installers and zips, Linux tar.gz archives, Android an APK or Play bundle. They land in app/.nsh/out,
// or in the folder of --out. Vanish is the offline bundle, VanishDesktop the compact option.
//
// --linux names what rust/scripts/build-linux.sh wrote; without it the script is run here. Windows
// and Linux bundles carry both servers. Compact packages carry their hashes and a local server.
// --part makes only the app, or for Windows only the server and Claude's worker beside it, and packs
// nothing. --finish takes both from --out, adds the servers of --linux and packs.
// .github/workflows/release.yml makes all parts at the same time that way, each on its own computer.
// --trial makes VanishTrial with an id of its own, which can be installed beside the real one. It
// opens no links and leaves the focus where it is.
//
// NSH names the nsh program, ISCC the compiler of Inno Setup 6, when they are not where such
// programs usually are. CARGO_TARGET_DIR is where Rust builds and where parts are kept.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, cpSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { installer } from "./installer.mjs";
import { checksum, deploymentIndex, packages } from "./release-files.mjs";
import { runnerProfile } from "./runner-profile.mjs";
import { version as readVersion } from "./version.mjs";

const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const rust = join(app, "../rust");
const NSH_VERSION = "0.11.1";

const { positionals, values } = parseArgs({
  allowPositionals: true,
  options: { out: { type: "string" }, linux: { type: "string" }, trial: { type: "boolean", default: false }, play: { type: "boolean", default: false }, part: { type: "string" }, finish: { type: "boolean", default: false } },
});
const target = positionals[0];
if (!["windows", "linux", "android"].includes(target) || positionals.length > 1 || (values.play && target !== "android") || (values.part && (values.finish || !(target === "windows" ? ["app", "server"] : ["app"]).includes(values.part)))) {
  console.error("node app/scripts/package.mjs windows|linux|android [--out <folder>] [--linux <folder>] [--trial] [--play] [--part app|server | --finish]");
  process.exit(2);
}
const out = resolve(values.out ?? join(app, ".nsh/out"));
const built = resolve(rust, process.env.CARGO_TARGET_DIR ?? "target");
const parts = join(built, "parts");
const windows = target === "windows";
const exe = windows ? ".exe" : "";
const { version, build } = readVersion();
const name = values.trial ? "VanishTrial" : "Vanish";
Object.assign(process.env, runnerProfile());

function run(program, args, cwd = app) {
  const shown = [program, ...args].join(" ");
  console.log(`\n> ${shown.length > 200 ? `${shown.slice(0, 200)}…` : shown}`);
  const started = Date.now();
  execFileSync(program, args, { cwd, stdio: "inherit" });
  console.log(`  ${Math.round((Date.now() - started) / 1000)} s`);
}

const says = (program, args) => {
  const { status, stdout } = spawnSync(program, args, { encoding: "utf8" });
  return status === 0 ? stdout.trim() : null;
};

/** Everything that is missing, said at once and before anything is built. */
function tools() {
  const missing = [];
  const need = (found, what) => found || missing.push(what);
  const nsh = process.env.NSH ?? (process.env.PATH ?? "").split(delimiter).map((folder) => join(folder, process.platform === "win32" ? "nsh.exe" : "nsh")).find(existsSync) ?? "nsh";
  const found = says(nsh, ["--version"]);
  if (!values.finish) need(found?.startsWith(`nsh ${NSH_VERSION} `), `nsh ${NSH_VERSION}: ${found ? `${nsh} is ${found}` : `${nsh} does not run`}. NSH names the right one.`);
  if (!values.finish) need(says("cargo", ["--version"]), "cargo (https://rustup.rs)");
  if (target === "android") {
    for (const name of ["ANDROID_HOME", "ANDROID_NDK_HOME", "JAVA_HOME"]) need(existsSync(process.env[name] ?? ""), `${name}: the folder it names`);
    return { nsh, missing };
  }
  need(process.platform === (windows ? "win32" : "linux"), `${windows ? "Windows" : "Linux"}: nsh makes this package only there`);
  // npm is a script on Windows.
  if (!values.finish) need(says(process.platform === "win32" ? "npm.cmd" : "npm", ["--version"]) ?? existsSync(join(dirname(process.execPath), "npm.cmd")), "npm, for Claude's worker");
  if (values.linux) {
    for (const file of linuxFiles) need(existsSync(join(values.linux, file)), join(values.linux, file));
  } else if (!values.part) {
    for (const program of ["cargo-zigbuild", "zig"]) need(says(program, program === "zig" ? ["version"] : ["--version"]), `${program}, for the servers of Linux computers (or --linux <folder> with finished ones)`);
  }
  const iscc = [process.env.ISCC, ...["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].map((base) => join(process.env[base] ?? "", base === "LOCALAPPDATA" ? "Programs" : "", "Inno Setup 6/ISCC.exe"))].find((file) => file && existsSync(file));
  if (windows && !values.part) need(iscc, "Inno Setup 6 (winget install JRSoftware.InnoSetup), or ISCC with the path of ISCC.exe");
  return { nsh, iscc, missing };
}

const machine = process.arch === "arm64" ? "aarch64" : "x86_64";
const names = packages(name, version, machine);
const linuxFiles = Object.keys(names.servers).flatMap((arch) => [`${arch}/vanish`, `${arch}/claude.tar.zst`]);
const local = process.arch === "arm64" ? "linux-arm64" : "linux-x64";

function size(at) {
  const stat = statSync(at);
  return stat.isDirectory() ? readdirSync(at).reduce((sum, entry) => sum + size(join(at, entry)), 0) : stat.size;
}

function mb(path) {
  return `${(size(path) / 1e6).toFixed(1).padStart(7)} MB`;
}

/** Runs `work` while nsh.json says what this package is. */
function withConfig(change, work) {
  const file = join(app, "nsh.json");
  const before = readFileSync(file, "utf8");
  writeFileSync(file, `${JSON.stringify({ ...JSON.parse(before), version, build, ...change }, null, 2)}\n`);
  try {
    work();
  } finally {
    writeFileSync(file, before);
  }
}

/** The notices in the app are those of what it is built from. Checked for Windows only: the list is the same everywhere. */
function licenses(worker) {
  const file = join(app, "ext/vanish-native/src/settings/licenses.json");
  const before = readFileSync(file, "utf8");
  run(process.execPath, [join(app, "scripts/licenses.mjs"), join(dirname(nsh), ".."), worker]);
  if (readFileSync(file, "utf8") !== before) {
    console.error(`${file} was old and has been written anew. Look at it, commit it and start again.`);
    process.exit(1);
  }
}

/** Claude's worker for this system. Made once for each version of it. */
function claude(system) {
  const worker = join(rust, "crates/vanish-claude/worker");
  const hash = createHash("sha256");
  for (const file of ["ship.mjs", "worker.mjs", "package.json", "package-lock.json", ".npmrc"]) hash.update(readFileSync(join(worker, file)));
  const folder = join(parts, `claude-${system}-${hash.digest("hex").slice(0, 12)}`);
  if (!existsSync(folder)) {
    rmSync(`${folder}.new`, { recursive: true, force: true });
    mkdirSync(parts, { recursive: true });
    run(process.execPath, [join(worker, "ship.mjs"), system, `${folder}.new`]);
    renameSync(`${folder}.new`, folder);
  }
  return folder;
}

const { nsh, iscc, missing } = tools();
if (missing.length > 0) {
  console.error(`Missing for ${target}:\n${missing.map((what) => `  ${what}`).join("\n")}`);
  process.exit(1);
}
console.log(`${name} ${version} (${build}) for ${target}`);
const { window } = JSON.parse(readFileSync(join(app, "nsh.json"), "utf8"));
const change = values.trial ? { name, id: "dev.rusticstack.vanish.trial", schemes: undefined, window: { ...window, activate: false } } : {};

if (target === "android") {
  process.env.NSH = nsh;
  const format = values.play ? "aab" : "apk";
  withConfig(change, () => run(process.execPath, [join(app, "scripts/package-android.mjs"), "--format", format, "--out", out]));
  // Only the standalone updater produces a versioned copy.
  if (values.play) renameSync(join(out, `${name}.aab`), join(out, `${name}-${version}-android-aarch64.aab`));
  for (const file of readdirSync(out).filter((file) => file.endsWith(`.${format}`))) console.log(`${mb(join(out, file))}  ${join(out, file)}`);
  process.exit(0);
}

/** Whether this run builds the "app" or the "server". */
const builds = (part) => !values.finish && (values.part ?? part) === part;
const worker = windows && builds("server") && claude("win-x64");
if (worker) licenses(worker);
let linux = values.linux && resolve(values.linux);
if (!linux && !values.part) {
  linux = join(parts, "linux");
  run("bash", [join(rust, "scripts/build-linux.sh").replaceAll("\\", "/"), linux.replaceAll("\\", "/")], rust);
}

// What lies beside the app, where vanish-native looks for it (server.rs and machines.rs).
const server = new Map();
if (worker) {
  const programs = ["vanish", "vanish-ssh-askpass", "vanish-service"];
  run("cargo", ["build", "--release", "--locked", "-p", "vanish-server", "--bin", "vanish", "--bin", "vanish-service", "-p", "vanish-ssh", "--bin", "vanish-ssh-askpass"], rust);
  for (const program of programs) server.set(`${program}.exe`, join(built, "release", `${program}.exe`));
  server.set("claude", worker);
}
if (!windows && !values.part) {
  server.set("vanish-ssh-askpass", join(linux, local, "vanish-ssh-askpass"));
  for (const file of linuxFiles) if (file.startsWith(`${local}/`)) server.set(file, join(linux, file));
}

const folder = join(out, name);
if (!values.finish) rmSync(folder, { recursive: true, force: true });
if (builds("app")) {
  const started = Date.now();
  withConfig(change, () => run(nsh, ["package", "--target", target, "--out", out, "."]));
  const timings = process.env.VANISH_BUILD_TIMINGS;
  if (timings) writeFileSync(join(timings, "package.ms"), String(Date.now() - started));
}
function copyServer(to, from) {
  cpSync(from, join(folder, "server", to), { recursive: true });
  if (!windows && statSync(from).isFile() && !to.endsWith(".zst")) chmodSync(join(folder, "server", to), 0o755);
}
for (const [to, from] of server) copyServer(to, from);

if (!windows) {
  cpSync(join(app, "scripts/install.sh"), join(folder, "install.sh"));
  chmodSync(join(folder, "install.sh"), 0o755);
}

// nsh packed the folder before the server was in it. A release folder can also hold packages
// of the other system, including the Linux servers.
for (const file of readdirSync(out)) {
  if ((windows ? /\.zip$|-setup\.exe$/ : /\.tar\.gz$/).test(file) && (file.startsWith(`${name}.`) || file.startsWith(`${name}-`) || file.startsWith(`${name}Desktop-`))) rmSync(join(out, file));
}
if (values.part) {
  console.log(`${mb(folder)}  ${folder}, only the ${values.part}`);
  process.exit(0);
}
const results = [];
const script = join(out, `${name}-installer.iss`);
const template = windows && readFileSync(join(out, `${name}.iss`), "utf8");

function compress(file, program, args) {
  const started = Date.now();
  run(program, args, out);
  console.log(`Compression  ${file}  ${Date.now() - started} ms  ${statSync(join(out, file)).size} bytes`);
  results.push(file);
}

function pack(files) {
  console.log(`Installed  ${files[target]}  ${size(folder)} bytes`);
  if (!windows) return compress(files.linux, "tar", ["-czf", files.linux, name]);
  // Windows' own tar writes zip files. The one of Git does not.
  compress(files.windows, join(process.env.SystemRoot ?? "C:\\Windows", "System32/tar.exe"), ["-a", "-c", "-f", files.windows, name]);
  writeFileSync(script, installer(template, files.setup.slice(0, -4)));
  compress(files.setup, iscc, ["/Q", `/O${out}`, script]);
}

// The signed desktop archive carries the expected hashes so a reconnect need not
// read both Linux programs again. Only the compact package permits downloads.
const pins = await deploymentIndex(version, names.servers, (arch, file) => checksum(join(linux, arch, file)));
const index = join(folder, "server/deployment");
const offline = join(folder, "server/checksums");
rmSync(offline, { force: true });
for (const arch of Object.keys(names.servers)) {
  if (windows || arch !== local) rmSync(join(folder, "server", arch), { recursive: true, force: true });
}
writeFileSync(index, pins);
pack(names.compact);
rmSync(index);
writeFileSync(offline, pins);
for (const file of linuxFiles) {
  if (!server.has(file)) copyServer(file, join(linux, file));
  server.set(file, join(linux, file));
}
pack(names.offline);
if (windows) rmSync(script);

if (!windows) {
  // The headless installation is also the cache's source for SSH and WSL. Each archive has
  // one top-level directory, as required by the updater, and can be removed with install.sh.
  cpSync(join(app, "ext/vanish-native/src/settings/licenses.json"), join(folder, "licenses.json"));
  for (const [arch, file] of Object.entries(names.servers)) {
    const entries = ["install.sh", "licenses.json", `server/${arch}/vanish`, `server/${arch}/claude.tar.zst`];
    console.log(`Installed  ${file}  ${entries.reduce((sum, entry) => sum + size(join(folder, entry)), 0)} bytes`);
    compress(file, "tar", ["-czf", file, ...entries.map((entry) => `${name}/${entry}`)]);
  }
  rmSync(join(folder, "licenses.json"));
}

console.log("\nIn the package:");
console.log(`${mb(join(folder, `${name}${exe}`))}  the app`);
console.log(`${mb(join(folder, "nsh"))}  its screens and assets`);
for (const entry of server.keys()) console.log(`${mb(join(folder, "server", entry))}  server/${entry}`);
console.log("Made:");
for (const file of results) console.log(`${mb(join(out, file))}  ${join(out, file)}`);
