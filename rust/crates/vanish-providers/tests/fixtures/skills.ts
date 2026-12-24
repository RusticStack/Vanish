// Records which skills the TypeScript finds in the folders of skills-cases.json.
// Copy into apps/server of the TypeScript and run there:
//   node zz-vanish-skills.ts <skills-cases.json> <empty folder> <skills.jsonl>
import * as NodeServices from "@effect/platform-node/NodeServices";
import * as HostProcess from "@t3tools/shared/HostProcess";
import * as Effect from "effect/Effect";
import * as fs from "node:fs";
import * as path from "node:path";
import { discoverAntigravitySkills } from "./src/provider/Drivers/AntigravitySkills.ts";
import { discoverClaudeSkills, readClaudeSettingsEnv } from "./src/provider/Drivers/ClaudeSkills.ts";

const [casesPath, folder, output] = process.argv.slice(2) as [string, string, string];
const cases = JSON.parse(fs.readFileSync(casesPath, "utf8"));
const lines: string[] = [];
for (const [index, one] of cases.entries()) {
  const root = path.join(folder, String(index)).replaceAll("\\", "/");
  const fill = <T>(value: T): T =>
    value === undefined ? value : JSON.parse(JSON.stringify(value).replaceAll("$ROOT", root));
  for (const [name, contents] of Object.entries(fill(one.files) as Record<string, string | null>)) {
    const file = path.join(root, name);
    fs.mkdirSync(contents === null ? file : path.dirname(file), { recursive: true });
    if (contents !== null) fs.writeFileSync(file, contents);
  }
  const home = path.join(root, "home");
  fs.mkdirSync(home, { recursive: true });
  const cwd = one.cwd === undefined ? undefined : path.join(root, one.cwd);
  if (cwd) fs.mkdirSync(cwd, { recursive: true });
  const env = { HOME: home, USERPROFILE: home, ...fill(one.env) } as NodeJS.ProcessEnv;
  const config = { homePath: fill(one.homePath) ?? "", launchArgs: fill(one.launchArgs) ?? "" };
  const found =
    one.driver === "claude"
      ? discoverClaudeSkills(config, cwd, env)
      : discoverAntigravitySkills({
          cwd: cwd!,
          userHome: home,
          profileDirectory: path.join(root, "profile"),
          expandsHome: true,
        });
  const skills = await Effect.runPromise(
    found.pipe(
      Effect.provideService(HostProcess.HomeDirectory, home),
      Effect.provide(NodeServices.layer),
    ) as Effect.Effect<unknown>,
  );
  const text = JSON.stringify(skills).replaceAll("\\\\", "/").replaceAll(root, "$ROOT");
  lines.push(JSON.stringify({ driver: one.driver, name: one.name, output: JSON.parse(text) }));
}
fs.writeFileSync(output, lines.join("\n") + "\n");
