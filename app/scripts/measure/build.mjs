// The manual Startup workflow, or on a dedicated machine from the repository root:
//   node app/scripts/measure/build.mjs <output folder>
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { runnerProfile } from "../runner-profile.mjs";
import { copy, original } from "./copy.mjs";

const { GITHUB_SHA: commit, NSH: nsh = "nsh" } = process.env;
const folder = process.argv[2] ? resolve(process.argv[2]) : process.env.RUNNER_TEMP;
const compare = process.argv[2] ? "false" : process.env.COMPARE;
if (!process.argv[2] && (!commit || !folder || !["true", "false"].includes(compare))) throw new Error("Missing Startup workflow settings");
if (compare === "true" && commit === original) throw new Error("Select a different revision to compare with the original");

// Check both trees and all probes before paying for the first package.
const apps = [{ target: resolve("measurement"), output: "package" }];
if (compare === "true") apps.push({ target: resolve("previous"), output: "before", app: resolve("original/app") });
for (const app of apps) app.commit = copy(app.target, app.app, commit);
const results = join(folder, "results");
mkdirSync(results, { recursive: true });
const flags = runnerProfile();
console.log("NSH runner profile", flags);
for (const app of apps) {
  const start = Date.now();
  console.log("Packaging", app.commit);
  execFileSync(nsh, ["package", "--target", "windows", "--out", join(folder, app.output), "."], {
    cwd: app.target, env: { ...process.env, ...flags }, stdio: "inherit", windowsHide: true,
  });
  const result = { commit: app.commit, flags, packageMs: Date.now() - start };
  writeFileSync(join(results, app.output + ".json"), JSON.stringify(result, null, 2));
  console.log(result);
}
