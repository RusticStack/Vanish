// Packages the app for phones:
//   node scripts/package-android.mjs [options of nsh package, such as --abi x86_64 --out <folder>]
// ANDROID_KEYSTORE (with NSH_KEYSTORE_PASSWORD, and ANDROID_KEY_ALIAS when it is not "vanish")
// signs it; without one it carries the debug key and no phone updates to it from a signed one.
// NSH names the nsh program.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import "./android-jar.mjs";

const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const config = join(app, "nsh.json");
const { ANDROID_KEYSTORE: keystore, ANDROID_KEY_ALIAS: alias = "vanish", NSH: nsh = "nsh" } = process.env;

const options = process.argv.slice(2);
if (!options.includes("--abi")) options.push("--abi", "arm64-v8a");
if (keystore) options.push("--keystore", keystore, "--key-alias", alias);

// What other apps may share to Vanish. Not in nsh.json: Windows and Linux would offer the app
// for these files too.
const shared = { name: "Shared", contentTypes: ["public.data"], mimeTypes: ["text/plain", "text/*", "image/*", "video/*", "audio/*", "application/pdf", "application/json", "application/zip"] };
const before = readFileSync(config, "utf8");
const android = { ...JSON.parse(before), fileTypes: [shared] };
// Play manages updates. Without this section NSH reports no self-updating shell.
if (options.includes("aab") || options.includes("--format=aab")) delete android.updater;
writeFileSync(config, `${JSON.stringify(android, null, 2)}\n`);
try {
  execFileSync(nsh, ["package", "--target", "android", ...options, "."], { cwd: app, stdio: "inherit" });
} finally {
  writeFileSync(config, before);
}
