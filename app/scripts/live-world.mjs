// The real server with its replay provider, on data and repositories of its own: what the scripts
// *-live.mjs start their tests in. Everything lies in one folder.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const APP = "live-test";
/** What would lead the server, the app or a shell in it to a person's own accounts. */
const PERSONAL = /^((claude|anthropic|openai|codex|gemini|google|aws|gh|github|gt|gitea|orca)(_.*|code)?|vanish_(home|real_accounts|tailnet)|git_config_global)$/i;

/** An empty folder with a home, data and room for repositories. */
export function world(folder) {
  const root = resolve(folder);
  mkdirSync(root, { recursive: true });
  if (readdirSync(root).length > 0) throw new Error(`${root} is not empty.`);
  const at = (...parts) => join(root, ...parts).replaceAll("\\", "/");
  for (const name of ["home", "data", "work", "remote", "programs"]) mkdirSync(at(name));
  writeFileSync(at("home", ".gitconfig"), "[user]\n  name = Test\n  email = test@example.invalid\n[init]\n  defaultBranch = main\n[core]\n  autocrlf = false\n");

  // Only the system's own programs and Git are found, so no vendor's program is ever started.
  const vendors = ["claude", "codex", "agy", "gh", "gt", "orca", "orca-ide", "tailscale"].flatMap((name) => ["", ".exe", ".cmd"].map((end) => name + end));
  const PATH = process.env.PATH.split(delimiter).filter((dir) => !vendors.some((name) => existsSync(join(dir, name)))).join(delimiter);
  const home = at("home");
  // Windows reads these names in any case, and Git Bash writes some of them its own way.
  const programs = /^(path|program(files|w6432|files\(x86\)))$/i;
  const others = Object.fromEntries(Object.entries(process.env).filter(([name]) => !programs.test(name) && !PERSONAL.test(name)));
  const empty = at("programs").replaceAll("/", "\\");
  const env = { ...others, PATH, ProgramFiles: empty, "ProgramFiles(x86)": empty, ProgramW6432: empty, HOME: home, USERPROFILE: home, APPDATA: home, LOCALAPPDATA: home, HOMEDRIVE: home.slice(0, 2), HOMEPATH: home.slice(2).replaceAll("/", "\\"), XDG_CONFIG_HOME: home, VANISH_REPLAY: "1", VANISH_REPLAY_PAUSE: "8", GIT_TERMINAL_PROMPT: "0" };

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
    // The headless runner has no default data folder for the client's draft journal.
    env: { ...env, VANISH_HOME: at("app") },
    pid: server.pid,
    call,
    project: (id, folder) => call("projects.mutate", { type: "project.create", commandId: `p:${id}`, projectId: id, title: id, workspaceRoot: folder }),
    chat: (id, project, title, { account = "devReplay", model = "showcase", branch = null, worktree = null } = {}) =>
      dispatch("thread.create", { threadId: id, projectId: project, title, modelSelection: { instanceId: account, model }, runtimeMode: "full-access", interactionMode: "default", branch, worktreePath: worktree }),
    /** Uploads a text file for a message. */
    async file(name, text) {
      const about = { type: "file", name, mimeType: "text/plain", sizeBytes: Buffer.byteLength(text) };
      const { attachmentId, relativeUrl } = await call("attachments.createUploadUrl", about);
      const { ok, status } = await fetch(`http://127.0.0.1:${port}${relativeUrl}`, { method: "POST", headers: { "x-vanish-app": APP, "content-type": "text/plain" }, body: text });
      if (!ok) throw new Error(`The upload of ${name} was refused with ${status}.`);
      return { ...about, id: attachmentId };
    },
    say: (thread, text, more = {}) => dispatch("message.dispatch", { threadId: thread, messageId: `m:${commands}`, text, attachments: [], dispatchMode: { type: "start_immediately" }, ...more }),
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
