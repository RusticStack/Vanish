// Writes <driver>-checks.jsonl: what today's server shows for the scenarios of
// <driver>-scenarios.json, asked of the fake programs in tests/fake.
//
//   cp rust/crates/vanish-providers/tests/fixtures/checks.ts apps/server/zz-vanish-checks.ts
//   node --import file:///<this crate's tests folder>/fake/hooks.mjs \
//     apps/server/zz-vanish-checks.ts <this crate's tests folder> <empty folder> <driver>...
//   rm apps/server/zz-vanish-checks.ts
//
// No real program is started: PATH, HOME and every program path point into the two folders.
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";

import * as NodeServices from "@effect/platform-node/NodeServices";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as Logger from "effect/Logger";
import { ClaudeSettings, CodexSettings } from "@t3tools/contracts";
import * as HostProcess from "@t3tools/shared/HostProcess";

import { resolveClaudeModelCatalog } from "./src/provider/ClaudeModelCatalog.ts";
import { checkClaudeProviderStatus, probeClaudeCapabilities } from "./src/provider/ClaudeProvider.ts";
import { applyCodexModelCatalog } from "./src/provider/codexModelCatalog.ts";
import { checkCodexProviderStatus } from "./src/provider/CodexProvider.ts";
import { BUNDLED_MODEL_MANIFEST, resolveProviderCatalog } from "./src/provider/ModelManifest.ts";

const tests = NodePath.resolve(process.argv[2]!);
const root = NodePath.resolve(process.argv[3]!);
const windows = process.platform === "win32";
const NOW = Date.parse("2026-11-12T10:00:00.000Z");
const catalog = (driver: string) => resolveProviderCatalog(BUNDLED_MODEL_MANIFEST, driver as never, NOW) ?? undefined;
const drivers = process.argv.slice(4);
let out: string[] = [];
const save = (driver: string) => {
  NodeFS.writeFileSync(NodePath.join(tests, `fixtures/${driver}-checks.jsonl`), `${out.join("\n")}\n`);
  out = [];
};

const record = async (driver: string, index: number, home: string, name: string, check: Effect.Effect<any, any, any>) => {
  const answer = await Effect.runPromise(
    check.pipe(Effect.scoped, Effect.provide(NodeServices.layer), Effect.provide(Logger.layer([]))) as Effect.Effect<any>,
  );
  const plain = (value: unknown): unknown =>
    typeof value === "string"
      ? value.replaceAll(JSON.stringify(home).slice(1, -1), "$HOME").replaceAll(home, "$HOME")
      : Array.isArray(value)
        ? value.map(plain)
        : value && typeof value === "object"
          ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, key === "checkedAt" ? "$NOW" : plain(item)]))
          : value;
  out.push(JSON.stringify({ driver, index, name, output: plain(answer) }));
  console.error(driver, name);
};

const environment = (home: string, extra: Record<string, string>) => {
  const env: Record<string, string> = {
    PATH: [NodePath.dirname(process.execPath), ...(windows ? [`${process.env.SystemRoot}\\System32`] : ["/usr/bin", "/bin"])].join(windows ? ";" : ":"),
    HOME: home,
    USERPROFILE: home,
    ...extra,
  };
  for (const name of ["SystemRoot", "ComSpec", "PATHEXT", "TEMP", "TMP"]) if (process.env[name]) env[name] = process.env[name]!;
  return env;
};
const inHome = (settings: any, home: string) => JSON.parse(JSON.stringify(settings).replaceAll("$HOME", JSON.stringify(home).slice(1, -1)));

const scenarios = (driver: string) =>
  drivers.includes(driver) ? JSON.parse(NodeFS.readFileSync(NodePath.join(tests, `fixtures/${driver}-scenarios.json`), "utf8")) : [];
for (const [index, { name, settings, scenario }] of scenarios("codex").entries()) {
  const home = NodePath.join(root, `codex-${index}`);
  NodeFS.mkdirSync(home, { recursive: true });
  const file = NodePath.join(home, "scenario.json");
  NodeFS.writeFileSync(file, JSON.stringify(scenario));
  const config = Schema.decodeUnknownSync(CodexSettings as never)({
    binaryPath: NodePath.join(tests, "fake/bin", windows ? "codex.cmd" : "codex"),
    ...inHome(settings, home),
  }) as any;
  await record("codex", index, home, name, checkCodexProviderStatus(config, undefined, environment(home, { FAKE_CODEX: file }) as never).pipe(
    Effect.map((draft) => applyCodexModelCatalog(draft, catalog("codex"))),
  ));
}

if (drivers.includes("codex")) save("codex");

const claude = resolveClaudeModelCatalog(catalog("claudeAgent") as never);
for (const [index, { name, settings, env, files, ...scenario }] of scenarios("claude").entries()) {
  const home = NodePath.join(root, `claude-${index}`);
  NodeFS.mkdirSync(NodePath.join(home, ".claude"), { recursive: true });
  const file = NodePath.join(home, "scenario.json");
  NodeFS.writeFileSync(file, JSON.stringify(scenario));
  for (const [path, contents] of Object.entries(files ?? {})) NodeFS.writeFileSync(NodePath.join(home, path), contents as string);
  const config = Schema.decodeUnknownSync(ClaudeSettings as never)({
    binaryPath: NodePath.join(tests, "fake/bin", windows ? "claude.cmd" : "claude"),
    ...inHome(settings ?? {}, home),
  }) as any;
  const variables = environment(home, { FAKE_CLAUDE: file, ...env }) as never;
  await record("claude", index, home, name, checkClaudeProviderStatus(
    config,
    () => probeClaudeCapabilities(config, variables, home) as never,
    variables,
    home,
    claude,
  ).pipe(Effect.provideService(HostProcess.HomeDirectory, home)) as never);
}
if (drivers.includes("claude")) save("claude");
process.exit(0);
