// Records what the TypeScript server asks a model and what it makes of the answer, so that the
// Rust port can be compared with it. The product's name is changed in the recorded prompts, which
// is the one intended difference. Run in this folder, with the TypeScript checkout's folder:
//   VANISH_TYPESCRIPT=<checkout> node --import ./resolve-from-server.mjs texts.mjs
import * as NodeFS from "node:fs";
import { pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const root = process.env.VANISH_TYPESCRIPT;
const from = (path) => import(pathToFileURL(`${root}/${path}`).href);
const core = "packages/provider-core/src/server";
const Prompts = await from(`${core}/textGenerationPrompts.ts`);
const Utils = await from(`${core}/textGenerationUtils.ts`);
const Git = await from("packages/shared/src/git.ts");
const { extractJsonObject } = await from("packages/shared/src/schemaJson.ts");
const { codexExecLaunchArgs, codexMcpListLaunchArgs } = await from(
  "apps/server/src/provider/codexLaunchArgs.ts",
);

const emoji = "\u{1f600}";
// JSON in Rust has no half of a surrogate pair. Where TypeScript cuts a text there, Rust drops the
// half instead.
const whole = (text) => text.replace(/\p{Surrogate}/gu, "");
const long = (text, length) => whole(text.repeat(Math.ceil(length / text.length)).slice(0, length));
const image = { type: "image", id: "a", name: "screen.png", mimeType: "image/png", sizeBytes: 12 };
const file = { type: "file", id: "b", name: "notes.pdf", mimeType: "application/pdf", sizeBytes: 9 };
const many = Array.from({ length: 90 }, (_, n) => ({ ...file, name: `${emoji}${long("name-", 50)}${n}` }));

const prompts = [];
const schemas = {};
const prompt = (kind, input, build, schema = kind) => {
  const { prompt, outputSchema } = build(input);
  prompts.push({ kind, input, prompt: whole(prompt).replaceAll("T3 Code", "Vanish") });
  schemas[schema] = JSON.stringify(Utils.toJsonSchemaObject(outputSchema));
};

const change = { branch: "main", stagedSummary: "M a.ts", stagedPatch: "diff --git a b" };
const policy = (commitInstructions) => ({ kind: "custom", commitInstructions, inferRepositoryConventions: false });
for (const input of [
  change,
  { ...change, branch: null },
  { ...change, policy: policy("  Write like a pirate.\n ") },
  { ...change, policy: policy(" \n ") },
  { ...change, policy: policy(`x${long(emoji, 21_000)}`) },
  { ...change, stagedSummary: `x${long(emoji, 7_000)}`, stagedPatch: long("line \u00e9\n", 41_000) },
]) {
  prompt("commit", input, Prompts.buildCommitMessagePrompt);
  prompt("commit", { ...input, includeBranch: true }, Prompts.buildCommitMessagePrompt, "commitWithBranch");
}

const naming = (mode) => ({ mode, prefix: "me", instructions: " ticket-first \n" });
for (const mode of ["static", "semantic", "custom"]) {
  for (const input of [
    { message: "Fix the login" },
    { message: `x${long(emoji, 9_000)}`, attachments: [image, file] },
    { message: "", attachments: many },
  ]) {
    prompt("branch", { ...input, naming: naming(mode) }, Prompts.buildBranchNamePrompt);
  }
}

const forkSource = { title: 'The "old" one', history: "USER:\nbefore" };
const longHistory = { title: "T", history: `${long(`ab${emoji}`, 4_100)}${long(`${emoji}xyz`, 4_100)}` };
for (const previousTitle of [undefined, 'Say "hi"\u2028\n']) {
  for (const input of [
    { message: "Fix the login" },
    { message: "Fix the login", projectTitle: ' My "app" ', attachments: [image, file] },
    { message: "Fix the login", projectTitle: "  ", instructions: " In French.\n" },
    { message: "Fix the login", instructions: " \n", linkedContext: "https://github.com/o/r/pull/1\n{}" },
    { message: "after", forkSource },
    { message: "after", forkSource: longHistory, attachments: many, instructions: long("in", 20_002) },
    { message: `a${long(emoji, 4_000)}${long(`${emoji}b`, 4_200)}` },
    { message: `[Earlier content truncated]\n\n${long("abc\n", 8_100)}` },
    { message: "[Earlier content truncated]\n\nshort" },
  ]) {
    prompt("title", { ...input, previousTitle }, Prompts.buildThreadTitlePrompt);
  }
}

const each = (inputs, read) => inputs.map((input) => {
    const output = read(input);
    return { input, output: typeof output === "string" ? whole(output) : output };
  });
const recorded = {
  schemas,
  prompts,
  subjects: each(
    [
      "Add login.", " Add login... \nbody", "", " . ", "Add\r\nmore", "\ufeffAdd it", "a.b.",
      "x".repeat(72), `${"x".repeat(71)}${emoji}`, `${"x".repeat(70)} ${"y".repeat(9)}`,
      `${"x".repeat(70)}\u{1f468}\u200d\u{1f469}\u200d\u{1f467} tail`, `${"e\u0301".repeat(50)}`,
    ],
    Utils.sanitizeCommitSubject,
  ),
  titles: each(
    [
      "Fix login", ' "Fix login" ', "'Fix' and 'more'", '"', '""', "`a`", '{"title":"From JSON"}',
      '{"title":" \\"Quoted\\"\\nsecond"}', '{"title":3}', "a\tb \u00a0 c\u3000d", "\n\nLate\nmore",
      "", "   ", "title", `${long("word ", 200)}`, long(`ab${emoji}`, 130), long(`a${emoji}`, 131),
      "\u201cCurly\u201d", "'half", "x\u0085y",
    ],
    Utils.sanitizeThreadTitle,
  ),
  branches: [
    "Fix the login", " Feat/Add  Search!! ", "", "---", "\u00c4rger mit \u00df", "\u4fee\u590d", "a//b///c", "It's \"fine\"",
    "x_y-z_", `${"ab-".repeat(30)}`, "/lead/trail/", "Ko\u0301d \u0141\u00f3d\u017a", "feat/",
  ].flatMap((raw) => [
    ...[undefined, "me", " My Team/sub--dir /", "\u00fc/--/x"].map((prefix) => ({
      raw,
      mode: "static",
      prefix: prefix ?? "",
      output: Git.formatGeneratedBranchName(raw, { mode: "static", prefix: prefix ?? "", instructions: "" }),
    })),
    ...["semantic", "custom"].map((mode) => ({
      raw,
      mode,
      prefix: "me",
      output: Git.formatGeneratedBranchName(raw, { mode, prefix: "me", instructions: "" }),
    })),
  ]),
  branchesFromTitles: each(
    [
      "Fix the login", "\u00c4rger im Men\u00fc", "\u4fee\u590d login", "123 456", "", "a/b c",
      "Reconnect dropped websocket sessions after the laptop wakes", "x".repeat(60),
      "forty characters exactly in this one abc", "forty characters exactly in this one abcd e",
      "\u0421lick", "\u00aa ok",
    ],
    Git.branchNameFromTitle,
  ),
  objects: each(
    [
      '{"a":1}', 'Here: {"a":1} done', '```json\n{"a":{"b":"}"}}\n```', "none", "",
      'Use the "{" placeholder. {"a":1}', "{} then {\"a\":1}", "{}", "{ not json } {\"a\":1}",
      "{ not json }", '{"a":1', '{"a":1,} rest', '{"a":1 /* c */ , // x\n "b":2}', '{"a":"\\"}"} }',
      '{"a":"http://x"}', "{,}", '{"a":[1,,2]} {"b":1}',
    ],
    extractJsonObject,
  ),
  launchArgs: [
    "", "-c model=x --enable apps --enable web", "-cfoo=1 -pwork --profile=a", "--strict-config --oss",
    "--enable=plugins --enable=hooks --enable=codex_hooks --enable=x", "-c --enable hooks -c a=b",
    "--local-provider ollama --local-provider=lmstudio --search --sandbox read-only", "-c 'mcp_servers={a={}}'",
    "--disable apps --disable=hooks", "--config", "-c=x=1 -c==y", "--enable -x",
  ].map((input) => ({ input, exec: codexExecLaunchArgs(input), mcpList: codexMcpListLaunchArgs(input) })),
};
const out = new URL("../fixtures/texts.json.gz", import.meta.url);
NodeFS.mkdirSync(new URL(".", out), { recursive: true });
NodeFS.writeFileSync(out, gzipSync(JSON.stringify(recorded), { level: 9 }));
