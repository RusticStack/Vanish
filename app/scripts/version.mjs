// The version of Vanish: `[workspace.package] version` in rust/Cargo.toml and nowhere else.
//   node app/scripts/version.mjs          prints it
//   node app/scripts/version.mjs 1.2.0    sets it, also in the two Cargo.lock files
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const manifest = join(root, "rust/Cargo.toml");
const line = /(\[workspace\.package\][^[]*?^version = ")([^"]+)(")/m;

/** The version, and the number Android compares: both grow with each release. */
export function version() {
  const text = readFileSync(manifest, "utf8").match(line)?.[2];
  const parts = text?.match(/^(\d+)\.(\d{1,3})\.(\d{1,3})$/);
  if (!parts) throw new Error(`rust/Cargo.toml: "${text}" is not a version like 1.2.0`);
  const [major, minor, patch] = parts.slice(1).map(Number);
  return { version: text, build: major * 1_000_000 + minor * 1000 + patch };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const wanted = process.argv[2];
  if (wanted) {
    if (!/^\d+\.\d{1,3}\.\d{1,3}$/.test(wanted)) throw new Error(`"${wanted}" is not a version like 1.2.0`);
    writeFileSync(manifest, readFileSync(manifest, "utf8").replace(line, (_, before, __, after) => before + wanted + after));
    for (const folder of ["rust", "app/ext/vanish-native"]) {
      execFileSync("cargo", ["update", "--workspace", "--offline"], { cwd: join(root, folder), stdio: "inherit" });
    }
  }
  console.log(version().version);
}
