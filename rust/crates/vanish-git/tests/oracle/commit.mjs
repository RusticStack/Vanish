// Runs the TypeScript git driver (commit, push, hooks, review diffs) for the differential tests.
// One JSON request per stdin line, one JSON reply per stdout line.
import { createRequire } from "node:module";
import * as NodePath from "node:path";
import * as NodeReadline from "node:readline";
import * as NodeUtil from "node:util";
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
const Schema = await load("effect/Schema");
const NodeServices = await load("@effect/platform-node/NodeServices");
const NodeCrypto = await load("@effect/platform-node/NodeCrypto");
const Contracts = await load("@t3tools/contracts");
const SharedGit = await load("@t3tools/shared/git");
const Graphemes = await load("@t3tools/shared/graphemes");
const ServerConfig = await source("config.ts");
const Driver = await source("vcs/GitVcsDriver.ts");
const VcsProcess = await source("vcs/VcsProcess.ts");

const platform = Layer.mergeAll(NodeServices.layer, NodeCrypto.layer);
const config = ServerConfig.layerTest(process.cwd(), { prefix: "vanish-git-oracle-" });
const runtime = ManagedRuntime.make(
  Driver.layer.pipe(
    Layer.provideMerge(VcsProcess.layer),
    Layer.provideMerge(config),
    Layer.provideMerge(platform),
    Layer.provideMerge(Layer.succeed(References.MinimumLogLevel, "None")),
  ),
);
const driver = await runtime.runPromise(Effect.gen(function* () {
  return yield* Driver.GitVcsDriver;
}));

const preview = (input) =>
  Effect.gen(function* () {
    const decoded = yield* Schema.decodeUnknownEffect(Contracts.ReviewDiffPreviewInput)(input);
    const result = yield* driver.getReviewDiffPreview(decoded);
    return yield* Schema.encodeEffect(Contracts.ReviewDiffPreviewResult)(result);
  });

const commit = (input) => {
  const events = [];
  const record = (event) => Effect.sync(() => void events.push(event));
  const options = {
    ...input.options,
    progress: {
      onOutputLine: ({ stream, text }) => record({ kind: "line", stream, text }),
      onHookStarted: (name) => record({ kind: "start", name }),
      onHookFinished: ({ hookName, exitCode }) => record({ kind: "finish", name: hookName, exitCode }),
    },
  };
  return driver.commit(input.cwd, input.subject, input.body, options).pipe(
    Effect.match({
      onSuccess: (result) => ({ result, events }),
      onFailure: (error) => ({ error: describe(error), events }),
    }),
  );
};

const run = ({ op, input }) => {
  switch (op) {
    case "prepareCommitContext":
      return driver.prepareCommitContext(input.cwd, input.filePaths, input.options);
    case "commit":
      return commit(input);
    case "push":
      return driver.pushCurrentBranch(input.cwd, input.fallbackBranch ?? null, input.options);
    case "pushTarget":
      return driver.resolvePushTarget(input.cwd, input);
    case "pushState":
      return driver.statusDetailsRemote(input.cwd, {
        includeAheadOfDefault: false,
        requireUpstreamDivergence: true,
      });
    case "pushHooks":
      return driver.pushHooks(input.cwd);
    case "rangeContext":
      return driver.readRangeContext(input.cwd, input.baseRef);
    case "preview":
      return preview(input);
    case "fileContents":
      return driver.getReviewDiffFileContents(input);
    case "branchCommits":
      return driver.getReviewBranchCommits(input);
    case "execute":
      return driver.execute({ operation: "test", ...input });
    case "featureBranchName":
      return Effect.succeed(SharedGit.resolveAutoFeatureBranchName(input.existing, input.preferred));
    case "graphemePrefix":
      return Effect.succeed(Graphemes.graphemePrefix(input.text, input.limit));
    case "stripControl":
      return Effect.succeed(NodeUtil.stripVTControlCharacters(input.text));
    default:
      return Effect.die(new Error("unknown op " + op));
  }
};

const describe = (error) => ({
  tag: error?._tag ?? "Defect",
  detail: error?.detail ?? String(error),
  operation: error?.operation,
  command: error?.command,
  argumentCount: error?.argumentCount,
  exitCode: error?.exitCode,
  stdoutLength: error?.stdoutLength,
  stderrLength: error?.stderrLength,
  outputLength: error?.outputLength,
  reason: error?.reason,
  hooks:
    error?.cause?._tag === "PushHooksUnapprovedError"
      ? { files: error.cause.files, commands: error.cause.commands, digest: error.cause.digest }
      : undefined,
});

const reply = (value) => process.stdout.write(JSON.stringify(value) + "\n");

for await (const line of NodeReadline.createInterface({ input: process.stdin })) {
  if (line.trim() === "") continue;
  try {
    const request = JSON.parse(line);
    let effect = run(request);
    if (request.input.policy !== undefined) {
      effect = effect.pipe(Effect.provideService(Driver.RepositoryHooks, request.input.policy));
    }
    const value = await runtime.runPromise(effect);
    reply({ ok: value ?? null });
  } catch (error) {
    reply({ error: describe(error) });
  }
}
await runtime.dispose();
