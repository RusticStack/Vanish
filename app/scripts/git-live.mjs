// Runs GitLive.test.tsx against the real server: node scripts/git-live.mjs <vanish program> <empty folder>
// Everything lies in that folder: the server's data and home, the repositories, and the bare
// repositories that stand for the remote. NSH names the nsh program.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [program, folder] = process.argv.slice(2);
if (!program || !folder) throw new Error("git-live.mjs <vanish program> <empty folder>");
const root = resolve(folder);
mkdirSync(root, { recursive: true });
if (readdirSync(root).length > 0) throw new Error(`${root} is not empty.`);
const at = (...parts) => join(root, ...parts).replaceAll("\\", "/");
for (const name of ["home", "data", "work", "remote"]) mkdirSync(at(name));
writeFileSync(at("home", ".gitconfig"), "[user]\n  name = Test\n  email = test@example.invalid\n[init]\n  defaultBranch = main\n[core]\n  autocrlf = false\n");

// Only the system's own programs and Git are found, so no vendor's program is ever started.
const vendors = ["claude", "codex", "agy", "gh"].flatMap((name) => ["", ".exe", ".cmd"].map((end) => name + end));
const PATH = process.env.PATH.split(delimiter).filter((dir) => !vendors.some((name) => existsSync(join(dir, name)))).join(delimiter);
const home = at("home");
const env = { ...process.env, PATH, Path: PATH, HOME: home, USERPROFILE: home, APPDATA: home, LOCALAPPDATA: home, XDG_CONFIG_HOME: home, VANISH_REPLAY: "1", GIT_TERMINAL_PROMPT: "0" };
for (const name of ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "VANISH_HOME", "ORCA_HOME", "GIT_CONFIG_GLOBAL"]) delete env[name];

const git = (cwd, ...args) => execFileSync("git", args, { cwd, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
const put = (dir, files) => {
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(join(dir, name, ".."), { recursive: true });
    writeFileSync(join(dir, name), text);
  }
};
const lines = (n, word) => Array.from({ length: n }, (_, i) => `${word} ${i + 1}\n`).join("");
/** A repository with one commit, and its bare remote. */
function repository(name, files) {
  const dir = at("work", name);
  mkdirSync(dir, { recursive: true });
  git(dir, "init", "-q", "-b", "main");
  put(dir, files);
  git(dir, "add", ".");
  git(dir, "commit", "-qm", "Start");
  const bare = at("remote", `${name.replaceAll("/", "-")}.git`);
  git(root, "clone", "-q", "--bare", dir, bare);
  git(dir, "remote", "add", "origin", bare);
  git(dir, "fetch", "-q");
  git(dir, "branch", "-q", "--set-upstream-to=origin/main", "main");
  return { dir, bare };
}

const harbor = repository("harbor", { "src/a.ts": lines(10, "a"), "src/b.ts": lines(10, "b"), "README.md": lines(3, "read") });
for (let i = 1; i <= 120; i += 1) git(harbor.dir, "branch", `topic/${i}`);
git(harbor.dir, "push", "-q", "origin", "main:refs/heads/remote-only");
git(harbor.dir, "fetch", "-q");
put(harbor.dir, { "src/a.ts": lines(12, "a"), "src/b.ts": lines(9, "b"), "src/new.ts": lines(4, "new") });

// Another clone pushed something, so this one is behind.
const lantern = repository("lantern", { "a.txt": "a\n" });
git(root, "clone", "-q", lantern.bare, at("work", "other"));
put(at("work", "other"), { "b.txt": "b\n" });
git(at("work", "other"), "add", ".");
git(at("work", "other"), "commit", "-qm", "Second");
git(at("work", "other"), "push", "-q");
git(lantern.dir, "fetch", "-q");

mkdirSync(at("work", "plain"));
put(at("work", "plain"), { "notes.txt": "notes\n" });

// A folder with two repositories in it, one of them changed.
mkdirSync(at("work", "suite"));
repository("suite/web", { "index.html": "web\n" });
repository("suite/docs", { "index.md": "docs\n" });
put(at("work", "suite", "web"), { "index.html": "web\nmore\n" });

const trees = repository("trees", { "a.txt": "a\n", "t3.json": JSON.stringify({ worktreeLayout: { create: "node make.mjs" } }) });
git(trees.dir, "worktree", "add", "-q", "-b", "side", at("work", "trees-side"));
put(at("work", "trees-side"), { "c.txt": "c\n" });

const port = 18000 + Math.floor(Math.random() * 2000);
const url = `ws://127.0.0.1:${port}`;
const server = spawn(program, ["serve", "--port", String(port), "--base-dir", at("data")], { cwd: home, env, stdio: ["ignore", "ignore", "inherit"] });
const state = at("data", "userdata", "server-runtime.json");
const began = Date.now();
while (!existsSync(state)) {
  if (server.exitCode !== null) throw new Error(`The server ended with ${server.exitCode}.`);
  if (Date.now() - began > 60_000) throw new Error("The server does not start.");
  await new Promise((go) => setTimeout(go, 50));
}

/** Asks the server over one connection. */
async function connect() {
  const socket = new WebSocket(`${url}/ws?orchestrationProtocol=2`, { headers: { "x-vanish-app": "git-live" } });
  await new Promise((go, fail) => {
    socket.onopen = go;
    socket.onerror = (event) => fail(new Error(`No connection: ${event.message}`));
  });
  const waiting = new Map();
  socket.onmessage = ({ data }) => {
    for (const answer of [JSON.parse(data)].flat()) {
      if (answer._tag === "Ping") socket.send('{"_tag":"Pong"}');
      if (answer._tag === "Exit") waiting.get(String(answer.requestId))?.(answer.exit);
    }
  };
  let last = 0;
  const call = async (tag, payload) => {
    const id = String((last += 1));
    const exit = await new Promise((go) => {
      waiting.set(id, go);
      socket.send(JSON.stringify({ _tag: "Request", id, tag, payload, headers: [] }));
    });
    if (exit._tag !== "Success") throw new Error(`${tag}: ${JSON.stringify(exit.cause)}`);
    return exit.value;
  };
  return { call, close: () => socket.close() };
}

let code = 1;
try {
  const { call, close } = await connect();
  const chat = async (name, title, worktree = null, branch = "main") => {
    const project = `project-${worktree ? "trees" : name}`;
    if (!worktree) await call("projects.mutate", { type: "project.create", commandId: `c:${project}`, projectId: project, title: name, workspaceRoot: at("work", name) });
    const thread = `thread-${name}`;
    await call("orchestration.dispatchCommand", {
      type: "thread.create", commandId: `c:${thread}`, createdBy: "user", creationSource: "web", threadId: thread, projectId: project, title,
      modelSelection: { instanceId: "devReplay", model: "command" }, runtimeMode: "full-access", interactionMode: "default", branch, worktreePath: worktree,
    });
  };
  await chat("harbor", "Work in harbor");
  await chat("lantern", "Work in lantern");
  await chat("plain", "Work in a plain folder", null, null);
  await chat("suite", "Work in several repositories", null, null);
  await chat("trees", "Work in trees");
  await chat("trees-side", "Work beside trees", at("work", "trees-side"), "side");
  close();

  const app = fileURLToPath(new URL("..", import.meta.url));
  const only = process.env.ONLY ? ["--filter", process.env.ONLY] : [];
  const test = spawn(process.env.NSH ?? "nsh", ["test", "GitLive.test.tsx", ...only], { cwd: app, env: { ...process.env, VANISH_SERVER: url }, stdio: "inherit" });
  code = await new Promise((go, fail) => test.on("error", fail).on("exit", (value) => go(value ?? 1)));

  // What the remotes and folders hold in the end.
  const log = (dir, branch) => git(dir, "log", "--format=%s", branch).split("\n");
  const report = {
    harborRemote: git(harbor.bare, "log", "--all", "--format=%S: %s"),
    harborLeft: git(harbor.dir, "status", "--short", "--branch"),
    lantern: log(lantern.dir, "main"),
    plain: existsSync(at("work", "plain", ".git")),
    side: existsSync(at("work", "trees-side")),
    trees: git(trees.dir, "worktree", "list"),
  };
  console.log(JSON.stringify(report, null, 1));
} finally {
  await fetch(`http://127.0.0.1:${port}/api/shutdown`, { method: "POST", headers: { "x-vanish-app": "git-live" } });
  await new Promise((go) => (server.exitCode === null ? server.on("exit", go) : go()));
}
process.exit(code);
