// Runs the TypeScript git status code for the differential tests.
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
const ManagedRuntime = await load("effect/ManagedRuntime");
const References = await load("effect/References");
const NodeServices = await load("@effect/platform-node/NodeServices");
const NodeCrypto = await load("@effect/platform-node/NodeCrypto");
const Driver = await source("vcs/GitVcsDriver.ts");
const ServerConfig = await source("config.ts");

const runtime = ManagedRuntime.make(
  Driver.layer.pipe(
    Layer.provideMerge(
      ServerConfig.layerTest(process.cwd(), { prefix: "vanish-status-oracle-" }),
    ),
    Layer.provideMerge(Layer.mergeAll(NodeServices.layer, NodeCrypto.layer)),
    Layer.provideMerge(Layer.succeed(References.MinimumLogLevel, "None")),
  ),
);

// For the benchmark: what this process has used, and where git should trace.
const bench = ({ op, input }) => {
  if (op === "usage") {
    const { user, system } = process.cpuUsage();
    return Effect.succeed({
      cpuMs: (user + system) / 1000,
      peakRssKb: process.resourceUsage().maxRSS,
    });
  }
  if (op === "trace") {
    if (input.directory === null) delete process.env.GIT_TRACE2_EVENT;
    else process.env.GIT_TRACE2_EVENT = input.directory;
    return Effect.succeed(null);
  }
  return null;
};

const run = (request) => bench(request) ?? status(request);

const status = ({ op, input }) =>
  Effect.flatMap(Driver.GitVcsDriver, (driver) => {
    if (op === "readStatusPoll") {
      return driver
        .readStatusPoll(input.cwd, input.branch, input.refreshUpstream)
        .pipe(Effect.map((poll) => poll?.details ?? null));
    }
    return driver[op](input.cwd, input.options);
  });

const reply = (value) => process.stdout.write(JSON.stringify(value) + "\n");

for await (const line of NodeReadline.createInterface({ input: process.stdin })) {
  if (line.trim() === "") continue;
  try {
    const value = await runtime.runPromise(run(JSON.parse(line)));
    reply({ ok: value ?? null });
  } catch (error) {
    reply({ error: { tag: error?._tag ?? "Defect", detail: error?.detail ?? String(error) } });
  }
}
await runtime.dispose();
