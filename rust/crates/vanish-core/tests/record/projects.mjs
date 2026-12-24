// Records what `planProjectCommand` answers, with the owner of a folder found as `ProjectStore.ts`
// finds it. The function is pure, so nothing runs around it.
// Usage: node projects.mjs <TypeScript checkout> <fixtures dir>
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const [repo, out] = process.argv.slice(2);
const source = join(repo, "apps/server/src/orchestration-v2/ProjectCommands.ts");
const load = (path) => import(pathToFileURL(path).href);
const effect = (name) => load(createRequire(source).resolve(`effect/${name}`));
const { planProjectCommand } = await load(source);
const { isWindowsAbsolutePath, normalizeProjectPathForComparison: key } = await load(
  join(repo, "packages/shared/src/path.ts"),
);
const DateTime = await effect("DateTime");
const Result = await effect("Result");

const now = "2026-01-01T00:00:00.000Z";
const earlier = "2025-12-01T00:00:00.000Z";
const project = (projectId, workspaceRoot, more = {}) => ({
  projectId,
  title: projectId,
  hasCustomTitle: false,
  workspaceRoot,
  defaultModelSelection: null,
  defaultThreadEnvMode: null,
  autoPull: false,
  faviconPath: null,
  projectIcon: null,
  scripts: [],
  trackedFolders: [],
  pinnedAt: null,
  archivedAt: null,
  createdAt: earlier,
  updatedAt: earlier,
  deletedAt: null,
  ...more,
});
const script = (id) => ({ id, name: "Run", command: "bun dev", icon: "play", runOnWorktreeCreate: false });
const model = { instanceId: "codex", model: "gpt-5.5" };
const folder = [{ path: "/work/docs", name: "Docs" }];
const a = project("a", "/work/a");
const b = project("b", "/work/b");
const win = project("win", "C:\\Work\\App");
const gone = project("gone", "/work/gone", { deletedAt: earlier });
const kept = project("a", "/work/a", { pinnedAt: earlier, archivedAt: earlier, scripts: [script("Bad_Id")] });

const cases = [];
const add = (command, projects = []) => {
  const target = projects.find((row) => row.projectId === command.projectId);
  const root = command.type === "project.delete" ? undefined : command.workspaceRoot;
  const active = projects.filter((row) => row.deletedAt === null);
  const workspaceOwner =
    root === undefined
      ? undefined
      : (active.find((row) => row.workspaceRoot === root) ??
        (isWindowsAbsolutePath(root)
          ? active.find((row) => key(row.workspaceRoot) === key(root))
          : undefined));
  const planned = planProjectCommand({
    command,
    state: { project: target, workspaceOwner },
    eventId: "event:1",
    now: DateTime.makeUnsafe(now),
  });
  cases.push({
    k: "case",
    command,
    projects,
    now,
    out: Result.isSuccess(planned)
      ? { event: planned.success }
      : { error: { tag: planned.failure._tag, message: planned.failure.message } },
  });
};
const create = (more, projects) =>
  add({ type: "project.create", commandId: "cmd", projectId: "new", title: "New", workspaceRoot: "/work/new", ...more }, projects);
const update = (more, projects = [a, b]) =>
  add({ type: "project.meta.update", commandId: "cmd", projectId: "a", ...more }, projects);
const remove = (projectId, projects) => add({ type: "project.delete", commandId: "cmd", projectId }, projects);

create({});
create({}, [a, gone]);
create({ defaultModelSelection: null });
create({ defaultModelSelection: model, scripts: [script("dev"), script("0-x")], trackedFolders: folder });
create({ scripts: [], trackedFolders: [] });
create({ projectId: "a" }, [a]);
create({ projectId: "gone" }, [gone]);
create({ workspaceRoot: "/work/a" }, [a]);
create({ workspaceRoot: "/work/a/" }, [a]);
create({ workspaceRoot: "/WORK/a" }, [a]);
create({ workspaceRoot: "/work/gone" }, [gone]);
create({ workspaceRoot: "/work/a" }, [project("a", "/work/a", { archivedAt: earlier })]);
for (const root of ["C:\\Work\\App", "c:/work/app", "C:\\Work\\App\\", " C:/WORK/APP/ ", "C:\\Work", "\\\\host\\share"]) {
  create({ workspaceRoot: root }, [win]);
}
create({ workspaceRoot: "c:\\" }, [project("drive", "C:/")]);
create({ workspaceRoot: "c:" }, [project("drive", "C:/")]);
create({ workspaceRoot: "\\\\HOST\\Share" }, [project("unc", "\\\\host\\share\\")]);
for (const id of ["Dev", "-dev", "a_b", "a".repeat(24), "a".repeat(25), "é", "👍"]) create({ scripts: [script(id)] });
create({ projectId: "a", scripts: [script("Dev")], workspaceRoot: "/work/b" }, [a, b]);
create({ scripts: [script("Dev")], workspaceRoot: "/work/b" }, [a, b]);

update({});
update({}, []);
update({}, [project("a", "/work/a", { deletedAt: earlier })]);
update({ title: "Renamed", autoPull: true, faviconPath: "icon.png", defaultThreadEnvMode: "worktree" });
update({ defaultModelSelection: model, trackedFolders: folder });
update({ defaultModelSelection: null, defaultThreadEnvMode: null, faviconPath: null, projectIcon: null, trackedFolders: [], scripts: [], autoPull: false });
update({ projectIcon: { kind: "emoji", emoji: "🎉" } });
// Only letters and digits: the contract refuses the rest before a command is planned.
for (const text of ["A", "AB", "ABC", "e\u0301x", "e\u0301xy", "क्षx", "क्षxy", "1a"]) {
  update({ projectIcon: { kind: "monogram", text, color: "blue" } });
}
update({ workspaceRoot: "/work/a" });
update({ workspaceRoot: "/work/b" });
update({ workspaceRoot: "/work/c" });
update({ pinned: true, archived: true });
update({ pinned: false, archived: false });
update({ pinned: true, archived: true }, [kept]);
update({ pinned: false, archived: false }, [kept]);
update({ scripts: [script("Bad_Id"), script("ok")] }, [kept]);
update({ scripts: [script("Other_Id")] }, [kept]);

remove("a", [a, b]);
remove("a", []);
remove("gone", [gone]);

const lines = cases.map((entry) => JSON.stringify(entry)).join("\n");
writeFileSync(join(out, "projects.jsonl.gz"), gzipSync(`${lines}\n`, { level: 9 }));
console.log(`${cases.length} cases`);
