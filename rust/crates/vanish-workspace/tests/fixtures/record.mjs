// Writes odd_names.output.json: what the TypeScript WorkspaceEntries service returns
// for the tree in odd_names.input.json. Run with `node record.mjs` after the server's
// dependencies are installed.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const server = join(here, "../../../../../apps/server");
const require = createRequire(join(server, "package.json"));
const load = (name) => import(pathToFileURL(require.resolve(name)).href);
const src = (name) => import(pathToFileURL(join(server, "src", name)).href);
const Effect = await load("effect/Effect");
const Layer = await load("effect/Layer");
const NodeServices = await load("@effect/platform-node/NodeServices");
const WorkspaceEntries = await src("workspace/WorkspaceEntries.ts");
const WorkspacePaths = await src("workspace/WorkspacePaths.ts");
const VcsProcess = await src("vcs/VcsProcess.ts");
const layer = WorkspaceEntries.layer.pipe(
  Layer.provideMerge(WorkspacePaths.layer),
  Layer.provideMerge(VcsProcess.layer),
  Layer.provideMerge(NodeServices.layer),
);

const input = JSON.parse(readFileSync(join(here, "odd_names.input.json"), "utf8"));
const cwd = mkdtempSync(join(tmpdir(), "odd-names-"));
for (const [name, contents] of Object.entries(input.files)) {
  mkdirSync(dirname(join(cwd, name)), { recursive: true });
  writeFileSync(join(cwd, name), contents);
}
const git = (...args) =>
  execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t.invalid", ...args], { cwd });
git("init", "-q");
git("add", "-A");
git("commit", "-qm", "fixture");

const output = { search: {}, content: {} };
const program = Effect.gen(function* () {
  const entries = yield* WorkspaceEntries.WorkspaceEntries;
  const listed = yield* entries.list({ cwd });
  output.list = { truncated: listed.truncated, entries: listed.entries.map((e) => [e.path, e.kind]) };
  for (const [query, kind] of input.search) {
    const found = yield* entries.search({ cwd, query, limit: 100, ...(kind ? { kind } : {}) });
    output.search[query + "|" + (kind ?? "")] = found.entries.map((e) => e.path);
  }
  for (const [query, flags] of input.content) {
    const found = yield* entries.searchContents({
      cwd,
      query,
      limit: 500,
      caseSensitive: flags.includes("c"),
      wholeWord: flags.includes("w"),
      useRegex: flags.includes("r"),
    });
    output.content[query + "|" + flags] = found.matches.map((m) => [
      m.path,
      m.lineNumber,
      m.matchRanges.map((r) => [r.start, r.end]),
    ]);
  }
});
await Effect.runPromise(Effect.scoped(program.pipe(Effect.provide(layer))));
writeFileSync(join(here, "odd_names.output.json"), JSON.stringify(output, null, 1) + "\n");
rmSync(cwd, { recursive: true, force: true });
process.exit(0);
