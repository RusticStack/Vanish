// Runs the TypeScript GitManager's stacked action (commit, feature branch, push) with stubbed
// text generation and forge. One JSON request per stdin line, one JSON reply per stdout line.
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
const Scope = await load("effect/Scope");
const NodeServices = await load("@effect/platform-node/NodeServices");
const NodeCrypto = await load("@effect/platform-node/NodeCrypto");
const ServerConfig = await source("config.ts");
const ServerSettings = await source("serverSettings.ts");
const Driver = await source("vcs/GitVcsDriver.ts");
const VcsProcess = await source("vcs/VcsProcess.ts");
const GitManager = await source("git/GitManager.ts");
const TextGeneration = await source("textGeneration/TextGeneration.ts");
const Registry = await source("sourceControl/SourceControlProviderRegistry.ts");
const ProviderRegistry = await source("provider/ProviderRegistry.ts");
const ProjectSetupScriptRunner = await source("project/ProjectSetupScriptRunner.ts");
const PullRequestService = await source("pullRequest/PullRequestService.ts");
const ProjectionStore = await source("orchestration-v2/ProjectionStore.ts");
const ProjectStore = await source("orchestration-v2/ProjectStore.ts");

// What the next action's text generation writes, and what it was asked.
let generated = null;
let requests = [];

const textGeneration = {
  generateCommitMessage: (input) =>
    Effect.sync(() => {
      requests.push({
        branch: input.branch,
        stagedSummary: input.stagedSummary,
        stagedPatch: input.stagedPatch,
        includeBranch: input.includeBranch === true,
      });
      return generated;
    }),
};
const provider = { kind: "github", listChangeRequests: () => Effect.succeed([]) };

const platform = Layer.mergeAll(NodeServices.layer, NodeCrypto.layer);
const config = ServerConfig.layerTest(process.cwd(), { prefix: "vanish-git-oracle-" });
const driverLayer = Driver.layer.pipe(
  Layer.provideMerge(VcsProcess.layer),
  Layer.provideMerge(config),
  Layer.provideMerge(platform),
);
const services = Layer.mergeAll(
  Layer.succeed(TextGeneration.TextGeneration, textGeneration),
  Layer.succeed(PullRequestService.PullRequestService, {}),
  Layer.succeed(ProjectionStore.ProjectionStoreV2, {}),
  Layer.succeed(ProjectStore.ProjectStoreV2, {}),
  Layer.succeed(Registry.SourceControlProviderRegistry, {
    resolve: () => Effect.succeed(provider),
    resolveHandle: () => Effect.succeed({ provider, context: null }),
    get: () => Effect.succeed(provider),
  }),
  Layer.succeed(ProjectSetupScriptRunner.ProjectSetupScriptRunner, {}),
  ProviderRegistry.layerEmpty,
  ServerSettings.ServerSettingsService.layerTest(),
).pipe(Layer.provideMerge(driverLayer));
const runtime = ManagedRuntime.make(
  services.pipe(Layer.provideMerge(Layer.succeed(References.MinimumLogLevel, "None"))),
);
const driver = await runtime.runPromise(Effect.gen(function* () {
  return yield* Driver.GitVcsDriver;
}));
const scope = await runtime.runPromise(Scope.make());
const manager = await runtime.runPromise(GitManager.make.pipe(Effect.provideService(Scope.Scope, scope)));

const describe = (error) => ({
  tag: error?._tag ?? "Defect",
  message: error?.message ?? String(error),
});

const stacked = ({ action, commit, actionId }) => {
  const events = [];
  generated = commit ?? null;
  requests = [];
  const progressReporter = { publish: (event) => Effect.sync(() => void events.push(event)) };
  return manager.runStackedAction(action, { actionId, progressReporter }).pipe(
    Effect.match({
      onSuccess: (result) => ({ result, events, requests }),
      onFailure: (error) => ({ error: describe(error), events, requests }),
    }),
  );
};

const run = ({ op, input }) => {
  switch (op) {
    case "stacked":
      return stacked(input);
    case "pushState":
      return driver.statusDetailsRemote(input.cwd, {
        includeAheadOfDefault: false,
        requireUpstreamDivergence: true,
      });
    case "status":
      return driver.statusDetails(input.cwd, { includeNumstat: false });
    case "localBranchNames":
      return driver.listLocalBranchNames(input.cwd);
    case "createAndSwitch":
      return driver
        .createRef({ cwd: input.cwd, refName: input.branch, startPoint: input.startPoint })
        .pipe(
          Effect.andThen(Effect.scoped(driver.switchRef({ cwd: input.cwd, refName: input.branch }))),
        );
    default:
      return Effect.die(new Error("unknown op " + op));
  }
};

const reply = (value) => process.stdout.write(JSON.stringify(value) + "\n");

for await (const line of NodeReadline.createInterface({ input: process.stdin })) {
  if (line.trim() === "") continue;
  try {
    const value = await runtime.runPromise(run(JSON.parse(line)));
    reply({ ok: value ?? null });
  } catch (error) {
    reply({ error: describe(error) });
  }
}
await runtime.dispose();
