// Packages the app with its server:
//   node scripts/package.mjs windows|linux --server <folder>
// The folder holds vanish(.exe) and vanish-ssh-askpass(.exe) for the target, and
// linux-x64/vanish and linux-arm64/vanish for computers reached over SSH. NSH names the nsh
// program, ISCC the compiler of Inno Setup 6 when an installer is wanted.
import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, readFileSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const [target, flag, from] = process.argv.slice(2);
if ((target !== "windows" && target !== "linux") || flag !== "--server" || !from) {
  console.error("node scripts/package.mjs windows|linux --server <folder>");
  process.exit(2);
}
const windows = target === "windows";
const server = resolve(from);
const exe = windows ? ".exe" : "";
const files = [`vanish${exe}`, `vanish-ssh-askpass${exe}`, "linux-x64/vanish", "linux-arm64/vanish"];
const missing = files.filter((file) => !existsSync(join(server, file)));
if (missing.length > 0) {
  console.error(`Missing in ${server}: ${missing.join(", ")}`);
  process.exit(1);
}

const run = (program, args, cwd) => execFileSync(program, args, { cwd, stdio: "inherit" });
run(process.env.NSH ?? "nsh", ["package", "--target", target], app);

const { name } = JSON.parse(readFileSync(join(app, "nsh.json"), "utf8"));
const out = join(app, ".nsh", "out");
const folder = join(out, name);
if (!existsSync(folder)) throw new Error(`nsh made no ${folder}`);
// The app looks for these beside its own program (server.rs and machines.rs of vanish-native).
for (const file of files) {
  const to = join(folder, "server", file);
  cpSync(join(server, file), to);
  if (!windows) chmodSync(to, 0o755);
}

// nsh packed the folder before the server was in it.
const archive = `${name}${windows ? ".zip" : ".tar.gz"}`;
rmSync(join(out, archive), { force: true });
if (windows) {
  // Windows' own tar writes zip files; the one of Git does not.
  run(join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe"), ["-a", "-c", "-f", archive, name], out);
  rmSync(join(out, `${name}-setup.exe`), { force: true });
  if (process.env.ISCC) run(process.env.ISCC, ["/Q", `${name}.iss`], out);
} else {
  run("tar", ["-czf", archive, name], out);
}
console.log(join(out, archive));
