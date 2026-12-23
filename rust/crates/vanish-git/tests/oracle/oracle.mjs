// Runs the TypeScript git checkpoint code for the differential tests.
// One JSON request per stdin line, one JSON reply per stdout line.
import { createRequire } from "node:module";
import * as NodePath from "node:path";
import * as NodeReadline from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = NodePath.dirname(fileURLToPath(import.meta.url));
const server =
  process.env.VANISH_TS_SERVER ?? NodePath.resolve(here, "../../../../../apps/server");
const require = createRequire(NodePath.join(server, "src/index.js"));
const load = (specifier) => import(pathToFileURL(require.resolve(specifier)).href);
const source = (file) => import(pathToFileURL(NodePath.join(server, "src", file)).href);

const Effect = await load("effect/Effect");
const Layer = await load("effect/Layer");
const Logger = await load("effect/Logger");
const ManagedRuntime = await load("effect/ManagedRuntime");
const References = await load("effect/References");
const NodeServices = await load("@effect/platform-node/NodeServices");
const NodeCrypto = await load("@effect/platform-node/NodeCrypto");
const Driver = await source("vcs/GitVcsDriver.ts");
const VcsProcess = await source("vcs/VcsProcess.ts");

const platform = Layer.mergeAll(NodeServices.layer, NodeCrypto.layer);
const runtime = ManagedRuntime.make(
  Layer.mergeAll(
    VcsProcess.layer.pipe(Layer.provide(platform)),
    platform,
    Layer.succeed(References.MinimumLogLevel, "None"),
  ),
);
const driver = await runtime.runPromise(Driver.makeVcsDriverShape());

const run = (request) => {
  const { op, input } = request;
  if (op === "detectRepository") return driver.detectRepository(input.cwd);
  if (op === "filterIgnoredPaths") return driver.filterIgnoredPaths(input.cwd, input.paths);
  if (op === "resolveCleanHead") return driver.checkpoints.resolveCleanHead(input.cwd);
  if (op === "prepareCheckpoint") return driver.checkpoints.prepareCheckpoint(input.cwd);
  if (op === "listWorkspaceFiles") return driver.listWorkspaceFiles(input.cwd);
  if (op === "listRemotes") return driver.listRemotes(input.cwd);
  if (op === "initRepository") return driver.initRepository(input);
  return driver.checkpoints[op](input);
};

const reply = (value) => process.stdout.write(JSON.stringify(value) + "\n");

for await (const line of NodeReadline.createInterface({ input: process.stdin })) {
  if (line.trim() === "") continue;
  try {
    const value = await runtime.runPromise(run(JSON.parse(line)));
    reply({ ok: value instanceof Set ? [...value].sort() : (value ?? null) });
  } catch (error) {
    reply({ error: { tag: error?._tag ?? "Defect", detail: error?.detail ?? error?.message ?? String(error) } });
  }
}
await runtime.dispose();
