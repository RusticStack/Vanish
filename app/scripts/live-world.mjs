// The real server with its replay provider, on data and repositories of its own: what the scripts
// *-live.mjs start their tests in. Everything lies in one folder.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const APP = "live-test";
/** What would lead the server or the app to a person's own accounts. */
const PERSONAL = ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "VANISH_HOME", "ORCA_HOME", "GIT_CONFIG_GLOBAL", "VANISH_REAL_ACCOUNTS", "ANTHROPIC_API_KEY", "OPENAI_API_KEY"];

/** An empty folder with a home, data and room for repositories. */
export function world(folder) {
  const root = resolve(folder);
  mkdirSync(root, { recursive: true });
  if (readdirSync(root).length > 0) throw new Error(`${root} is not empty.`);
  const at = (...parts) => join(root, ...parts).replaceAll("\\", "/");
  for (const name of ["home", "data", "work", "remote", "programs"]) mkdirSync(at(name));
  writeFileSync(at("home", ".gitconfig"), "[user]\n  name = Test\n  email = test@example.invalid\n[init]\n  defaultBranch = main\n[core]\n  autocrlf = false\n");

  // Only the system's own programs and Git are found, so no vendor's program is ever started, and
  // nobody's Tailscale tells its devices. That one is also looked for in the folder of all programs.
  const vendors = ["claude", "codex", "agy", "gh", "orca", "orca-ide", "tailscale"].flatMap((name) => ["", ".exe", ".cmd"].map((end) => name + end));
  const PATH = process.env.PATH.split(delimiter).filter((dir) => !vendors.some((name) => existsSync(join(dir, name)))).join(delimiter);
  const home = at("home");
  const programs = resolve(at("programs"));
  const own = { PATH, HOME: home, USERPROFILE: home, APPDATA: home, LOCALAPPDATA: home, XDG_CONFIG_HOME: home, ProgramFiles: programs, "ProgramFiles(x86)": programs, ProgramW6432: programs, VANISH_REPLAY: "1", VANISH_REPLAY_PAUSE: "8", GIT_TERMINAL_PROMPT: "0" };
  // Windows reads these names in any case, and Git Bash writes them in capitals.
  const replaced = new Set([...Object.keys(own), ...PERSONAL].map((name) => name.toUpperCase()));
  const env = { ...Object.fromEntries(Object.entries(process.env).filter(([name]) => !replaced.has(name.toUpperCase()))), ...own };

  const git = (cwd, ...args) => execFileSync("git", args, { cwd, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const put = (dir, files) => {
    for (const [name, content] of Object.entries(files)) {
      mkdirSync(join(dir, name, ".."), { recursive: true });
      writeFileSync(join(dir, name), content);
    }
  };
  /** A repository with one commit. */
  const repository = (name, files) => {
    const dir = at("work", name);
    mkdirSync(dir, { recursive: true });
    git(dir, "init", "-q", "-b", "main");
    put(dir, files);
    git(dir, "add", ".");
    git(dir, "commit", "-qm", "Start");
    return dir;
  };
  return { root, at, env, git, put, repository };
}

/** Starts `program` in a world. */
export async function serve({ at, env }, program) {
  const port = 18000 + Math.floor(Math.random() * 2000);
  const url = `ws://127.0.0.1:${port}`;
  const server = spawn(program, ["serve", "--port", String(port), "--base-dir", at("data")], { cwd: at("home"), env, stdio: ["ignore", "ignore", "inherit"] });
  const state = at("data", "userdata", "server-runtime.json");
  const began = Date.now();
  while (!existsSync(state)) {
    if (server.exitCode !== null) throw new Error(`The server ended with ${server.exitCode}.`);
    if (Date.now() - began > 60_000) throw new Error("The server does not start.");
    await new Promise((go) => setTimeout(go, 50));
  }

  const socket = new WebSocket(`${url}/ws?orchestrationProtocol=2`, { headers: { "x-vanish-app": APP } });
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
  /** Asks the server over one connection. */
  const call = async (tag, payload) => {
    const id = String((last += 1));
    const exit = await new Promise((go) => {
      waiting.set(id, go);
      socket.send(JSON.stringify({ _tag: "Request", id, tag, payload, headers: [] }));
    });
    if (exit._tag !== "Success") throw new Error(`${tag}: ${JSON.stringify(exit.cause)}`);
    return exit.value;
  };
  let commands = 0;
  const dispatch = (type, input) => call("orchestration.dispatchCommand", { type, commandId: `c:${(commands += 1)}`, createdBy: "user", creationSource: "web", ...input });

  return {
    url,
    env,
    pid: server.pid,
    call,
    project: (id, folder) => call("projects.mutate", { type: "project.create", commandId: `p:${id}`, projectId: id, title: id, workspaceRoot: folder }),
    chat: (id, project, title, { model = "showcase", branch = null, worktree = null } = {}) =>
      dispatch("thread.create", { threadId: id, projectId: project, title, modelSelection: { instanceId: "devReplay", model }, runtimeMode: "full-access", interactionMode: "default", branch, worktreePath: worktree }),
    say: (thread, text) => dispatch("message.dispatch", { threadId: thread, messageId: `m:${commands}`, text, attachments: [], dispatchMode: { type: "start_immediately" } }),
    async stop() {
      socket.close();
      await fetch(`http://127.0.0.1:${port}/api/shutdown`, { method: "POST", headers: { "x-vanish-app": APP } });
      await new Promise((go) => (server.exitCode === null ? server.on("exit", go) : go()));
    },
  };
}

/** Runs one test file of the app against a server of `serve`, in the same world; the exit code. NSH names the program. */
export async function test(file, { url, env }, args = []) {
  const app = fileURLToPath(new URL("..", import.meta.url));
  // What nsh and cargo keep in the home folder is no one's account.
  const tools = Object.fromEntries([["NSH_HOME", ".nsh"], ["CARGO_HOME", ".cargo"], ["RUSTUP_HOME", ".rustup"]].map(([name, folder]) => [name, process.env[name] ?? join(homedir(), folder)]));
  const run = spawn(process.env.NSH ?? "nsh", ["test", file, ...args], { cwd: app, env: { ...env, ...tools, VANISH_SERVER: url }, stdio: "inherit" });
  return new Promise((go, fail) => run.on("error", fail).on("exit", (code) => go(code ?? 1)));
}
