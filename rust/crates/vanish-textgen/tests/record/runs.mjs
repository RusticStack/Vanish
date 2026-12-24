// Records how the TypeScript server starts `claude` and `codex` for a short text: arguments,
// stdin and answer, with `../fake/vendor.mjs` in their place. Run it like `texts.mjs`.
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const home = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "vanish-textgen-record-"));
for (const key of Object.keys(process.env)) {
  if (/^(CLAUDE|ANTHROPIC|CODEX|OPENAI|T3CODE|MCP_|ENABLE_)/i.test(key)) delete process.env[key];
}
Object.assign(process.env, { HOME: home, USERPROFILE: home });

const root = process.env.VANISH_TYPESCRIPT;
const from = (path) => import(pathToFileURL(`${root}/${path}`).href);
const Effect = await import("effect/Effect");
const Layer = await import("effect/Layer");
const Schema = await import("effect/Schema");
const NodeServices = await import("@effect/platform-node/NodeServices");
const { ClaudeSettings, CodexSettings } = await import("@t3tools/contracts");
const { writeFakeCli } = await import("@t3tools/provider-testing/fakeCli");
const ServerConfig = await from("apps/server/src/config.ts");
const { makeClaudeTextGeneration } = await from("apps/server/src/textGeneration/ClaudeTextGeneration.ts");
const { makeCodexTextGeneration } = await from("apps/server/src/textGeneration/CodexTextGeneration.ts");

const fake = NodeFS.readFileSync(fileURLToPath(new URL("../fake/vendor.mjs", import.meta.url)), "utf8");
const layer = ServerConfig.ServerConfig.layerTest(home, NodePath.join(home, "base")).pipe(
  Layer.provideMerge(NodeServices.layer),
);

const png = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]);
const image = { type: "image", id: "shot", name: "shot.png", mimeType: "image/webp", sizeBytes: 11 };
const select = (instanceId, model, options) => ({
  instanceId,
  model,
  ...(options ? { options: Object.entries(options).map(([id, value]) => ({ id, value })) } : {}),
});
const change = { branch: "main", stagedSummary: "M a.ts", stagedPatch: "diff" };
const commit = { operation: "generateCommitMessage", input: change };
const branch = {
  operation: "generateBranchName",
  input: { message: "Fix the login", naming: { mode: "static", prefix: "me", instructions: "" } },
};
const title = { operation: "generateThreadTitle", input: { message: "Fix the login" } };
const titleWithImage = { ...title, input: { ...title.input, attachments: [image] } };

const claudeAnswer = (value) => ({ stdout: JSON.stringify({ type: "result", structured_output: value }) });
const message = { subject: "Add it.", body: " - x \n" };
const refused = "error: unknown option '--no-session-persistence'\n";
const claude = [
  { ...commit, model: "claude-haiku-5-5", plan: [claudeAnswer(message)] },
  { ...branch, model: "claude-haiku-5-5", plan: [claudeAnswer({ branch: "Fix/Login" })] },
  {
    ...title,
    model: "claude-opus-5-6",
    options: { effort: "high", fastMode: true, thinking: false },
    settings: { launchArgs: `--settings '{"env":{"A":"1"},"fastMode":false}'` },
    plan: [claudeAnswer({ title: "Fix login" })],
  },
  {
    ...titleWithImage,
    model: "claude-haiku-5-5",
    plan: [
      { stdout: `{"type":"system"}\n${claudeAnswer({ title: "Fix login" }).stdout}\n` },
    ],
  },
  {
    ...titleWithImage,
    model: "claude-haiku-5-5",
    plan: [
      { stdout: '{"type":"result","is_error":true,"result":"Images are not supported"}\n', code: 1 },
      claudeAnswer({ title: "Fix login" }),
      claudeAnswer({ title: "Again" }),
    ],
    times: 2,
  },
  { ...title, model: "claude-haiku-5-5", plan: [{ stderr: refused, code: 1 }, claudeAnswer({ title: "Old" })] },
  ...[
    { stdout: '{"is_error":true,"result":" Prompt is too long "}', stderr: "notice", code: 1 },
    { stdout: '[{"type":"x"},{"is_error":true,"errors":["[ede_diagnostic] a","Broken"]}]', code: 1 },
    { stdout: "plain", stderr: " why ", code: 2 },
    { stdout: " plain ", code: 2 },
    { code: 3 },
    { stdout: "not json" },
    { stdout: '{"type":"result"}' },
    { stdout: '[{"type":"result","result":"x"}]' },
    { stdout: '[{"type":"a"},{"type":"result","structured_output":{"title":"Listed"}}]' },
    claudeAnswer({ title: 3 }),
    claudeAnswer({ title: "Title" }),
  ].map((step) => ({ ...title, model: "claude-haiku-5-5", plan: [step] })),
];

const servers = (...names) => ({
  stdout: JSON.stringify(names.map((name) => ({ name, enabled: !name.startsWith("off"), extra: 1 }))),
});
const model = (slug, more) => ({ slug, name: slug, isCustom: false, capabilities: null, ...more });
const luna = [model("gpt-6-luna"), model("gpt-6-sol", { isDefault: true })];
const answered = (value) => ({ stdout: "log", answer: JSON.stringify(value) });
const codex = [
  { ...commit, model: "gpt-6-luna", models: luna, version: "0.174.0", plan: [servers(), answered(message)] },
  {
    ...branch,
    model: "gpt-6-luna",
    options: { reasoningEffort: "medium", fastMode: true },
    models: luna,
    version: "0.149.9",
    plan: [servers("docs", "off", "a.b", 'q"=x'), answered({ branch: "fix login" })],
  },
  {
    ...title,
    model: "gpt-6-luna",
    options: { serviceTier: "flex" },
    models: luna,
    version: "0.150.0-alpha.1",
    installedVersion: null,
    settings: { launchArgs: "-c 'mcp_servers={mine={command=\"x\"}}' --profile work --search --enable apps" },
    plan: [servers("mine"), answered({ title: "Fix login" })],
  },
  {
    ...titleWithImage,
    model: "gpt-9-gone",
    options: { reasoningEffort: "high", serviceTier: "flex" },
    models: luna,
    version: "0.150.0",
    settings: { launchArgs: "--strict-config" },
    plan: [servers(), { stdout: "codex-cli 0.160.9" }, answered({ title: "Fix login" })],
  },
  {
    ...title,
    model: "gpt-6-luna",
    models: [model("openai.gpt-6-luna")],
    version: null,
    settings: { launchArgs: "--strict-config" },
    plan: [servers(), { stdout: "codex-cli 0.161.0\n" }, answered({ title: "Fix login" })],
  },
  ...[
    [{ code: 1 }],
    [{ stdout: '[{"name":"a"}]' }],
    [servers(), { stderr: " no \n", stdout: "x", code: 1 }],
    [servers(), { stdout: "said", code: 1 }],
    [servers(), { code: 7 }],
    [servers(), { answer: "" }],
    [servers(), { answer: '{"title":1}' }],
    [servers(), { answer: 'text {"title":"x"}' }],
  ].map((plan) => ({ ...title, model: "gpt-6-luna", models: luna, version: "0.174.0", plan })),
];

const record = Effect.fn(function* (driver, cases) {
  const config = yield* ServerConfig.ServerConfig;
  NodeFS.mkdirSync(config.attachmentsDir, { recursive: true });
  // The file is not what its type says.
  NodeFS.writeFileSync(NodePath.join(config.attachmentsDir, "shot.webp"), png);
  const recorded = [];
  for (const [index, { operation, input, plan, times = 1, ...scenario }] of cases.entries()) {
    const folder = NodePath.join(home, `${driver}-${index}`);
    const project = NodePath.join(folder, "project");
    NodeFS.mkdirSync(project, { recursive: true });
    NodeFS.writeFileSync(NodePath.join(folder, "plan.json"), JSON.stringify(plan));
    const binaryPath = writeFakeCli({ directory: NodePath.join(folder, "bin"), name: driver, source: fake });
    const environment = { ...process.env, VANISH_FAKE: folder };
    const generation = driver === "claude"
      ? yield* makeClaudeTextGeneration(
          Schema.decodeSync(ClaudeSettings)({ ...scenario.settings, binaryPath }),
          environment,
        )
      : yield* makeCodexTextGeneration(
          Schema.decodeSync(CodexSettings)({ ...scenario.settings, binaryPath }),
          environment,
          Effect.succeed({
            models: scenario.models,
            version: scenario.version,
            ...("installedVersion" in scenario ? { installedVersion: scenario.installedVersion } : {}),
          }),
        );
    const outputs = [];
    for (let run = 0; run < times; run += 1) {
      outputs.push(
        yield* generation[operation]({
          ...input,
          cwd: project,
          modelSelection: select(driver, scenario.model, scenario.options),
        }).pipe(
          Effect.catch((error) => Effect.succeed({ error: error.detail })),
        ),
      );
    }
    const calls = NodeFS.readFileSync(NodePath.join(folder, "calls.jsonl"), "utf8")
      .replaceAll(JSON.stringify(NodePath.join(config.attachmentsDir, "shot.webp")).slice(1, -1), "<image>")
      .replaceAll("T3 Code", "Vanish")
      .trimEnd()
      .split("\n")
      .map((line) => JSON.parse(line));
    recorded.push({ operation, input, plan, ...scenario, calls, outputs });
  }
  return recorded;
});

const recorded = await Effect.runPromise(
  Effect.all({ claude: record("claude", claude), codex: record("codex", codex) }).pipe(
    Effect.provide(layer),
    Effect.scoped,
  ),
);
NodeFS.writeFileSync(
  new URL("../fixtures/runs.json.gz", import.meta.url),
  gzipSync(JSON.stringify(recorded), { level: 9 }),
);
if (process.argv.includes("--print")) console.log(JSON.stringify(recorded, null, 1));
NodeFS.rmSync(home, { recursive: true, force: true });
