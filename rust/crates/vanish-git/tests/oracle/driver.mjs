// Runs the TypeScript git driver for the refs, sync and worktree differential tests.
// One JSON request per stdin line, one JSON reply per stdout line.
import * as NodeFs from "node:fs/promises";
import { createRequire } from "node:module";
import * as NodePath from "node:path";
import * as NodeReadline from "node:readline";
import { pathToFileURL } from "node:url";

const server = process.env.VANISH_TS_SERVER;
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
const Config = await source("config.ts");

const platform = Layer.mergeAll(NodeServices.layer, NodeCrypto.layer);
const runtime = ManagedRuntime.make(
  Driver.layer.pipe(
    Layer.provideMerge(Config.layerTest(process.cwd(), process.env.VANISH_ORACLE_BASE)),
    Layer.provideMerge(platform),
    Layer.provideMerge(Layer.succeed(References.MinimumLogLevel, "None")),
  ),
);
const driver = await runtime.runPromise(Effect.service(Driver.GitVcsDriver));

const progressInto = (events) => {
  const push = (event) => Effect.sync(() => void events.push(event));
  return {
    onBranchCreated: () => push("branchCreated"),
    onWorktreeClaimed: (path) => push({ claimed: path }),
    onCheckoutProgress: () => Effect.void,
    onSubmodulesStarted: () => push("submodulesStarted"),
    onSubmodulesDisabled: ({ source }) => push({ submodulesDisabled: source }),
    onSubmoduleLine: () => Effect.void,
    onSubmodulesFinished: ({ ok }) => push({ submodulesFinished: ok }),
  };
};

// Vanish marks an unfinished worktree with its own name; the original looks for its own.
const ownLocks = async (cwd) => {
  const registrations = NodePath.join(cwd, ".git", "worktrees");
  const names = await NodeFs.readdir(registrations).catch(() => []);
  for (const name of names) {
    const lock = NodePath.join(registrations, name, "locked");
    const reason = await NodeFs.readFile(lock, "utf8").catch(() => "");
    if (reason.startsWith("vanish-create-")) {
      await NodeFs.writeFile(lock, reason.replace("vanish-create-", "t3-create-"));
    }
  }
};

const reply = (value) => process.stdout.write(JSON.stringify(value) + "\n");
const fields = [
  "operation",
  "command",
  "cwd",
  "argumentCount",
  "exitCode",
  "stdoutLength",
  "stderrLength",
  "outputLength",
  "reason",
  "detail",
];

for await (const line of NodeReadline.createInterface({ input: process.stdin })) {
  if (line.trim() === "") continue;
  const { op, args } = JSON.parse(line);
  const events = [];
  try {
    if (op === "removeWorktree") await ownLocks(args[0].cwd);
    if (op === "createWorktree") args[1] = { ...args[1], progress: progressInto(events) };
    let value = await runtime.runPromise(driver[op](...args));
    if (op === "createWorktree") value = { ...value, events };
    reply({ ok: value ?? null });
  } catch (error) {
    const described = { _tag: error?._tag ?? "Defect" };
    for (const field of fields) if (error?.[field] !== undefined) described[field] = error[field];
    if (error?._tag === undefined) described.detail = String(error?.stack ?? error);
    reply(op === "createWorktree" ? { error: described, events } : { error: described });
  }
}
await runtime.dispose();
