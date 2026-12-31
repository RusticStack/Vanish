// Runs MachinesLive.test.tsx against two real servers, the computers "Desk" and "Laptop" of one
// person: node scripts/machines-live.mjs <vanish program> <empty folder>
// It needs a development build and Windows: the agents are the stand-ins of vanish-server's tests,
// which only such a build starts. ONLY names the test to run.
import assert from "node:assert/strict";
import { readFile, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { serve, test, world } from "./live-world.mjs";

const [program, folder] = process.argv.slice(2);
if (!program || !folder) throw new Error("machines-live.mjs <vanish program> <empty folder>");
const ORIGIN = "https://git.example.invalid/acme/harbor.git";
const codex = { account: "codex", model: "gpt-test" };
const standIns = fileURLToPath(new URL("../../rust/crates/vanish-server/tests/fake/", import.meta.url));

/** A computer whose agents are stand-ins and that finds the others in a file. */
function computer(name) {
  const place = world(`${folder}/${name.toLowerCase()}`);
  const { at, env, put } = place;
  const log = at("agents.log");
  const start = (agent) => `@"${process.execPath}" "${standIns}vendors.mjs" "${log}" ${agent} %*\r\n`;
  put(at(), {
    "agents.log": "",
    "home/.codex/fake.json": JSON.stringify({ models: [codex.model] }),
    "codex.cmd": start("codex"),
    "claude.cmd": start("claude"),
    "agy.cmd": start("agy"),
    "claude-worker/worker.mjs": `import { pathToFileURL } from "node:url";\nglobalThis.fakeLog = ${JSON.stringify(log)};\nawait import(pathToFileURL(${JSON.stringify(`${standIns}claude-worker/worker.mjs`)}));\n`,
    "others.json": "[]",
  });
  delete env.VANISH_REPLAY;
  Object.assign(env, { VANISH_FAKE_PROGRAMS: at(), VANISH_ENVIRONMENT_LABEL: name, VANISH_OTHER_COMPUTERS: at("others.json"), VANISH_LOGIN_ENVIRONMENT: "1" });
  return place;
}

const desk = computer("Desk");
const laptop = computer("Laptop");
const harbor = desk.repository("harbor", { "src/a.ts": "one\ntwo\n", "README.md": "Harbor\n" });
const there = laptop.at("work", "harbor");
laptop.git(laptop.root, "clone", "-q", harbor, there);
desk.git(harbor, "remote", "add", "origin", ORIGIN);
laptop.git(there, "remote", "set-url", "origin", ORIGIN);
desk.git(harbor, "switch", "-qc", "faster");
desk.put(harbor, { "src/b.ts": "not pushed\n" });
desk.git(harbor, "add", ".");
desk.git(harbor, "commit", "-qm", "Not pushed");
desk.put(harbor, { "src/a.ts": "one\ntwo\nonly in the index\n" });
desk.git(harbor, "add", "src/a.ts");
desk.put(harbor, { "src/a.ts": "one\ntwo\nthree\n", "src/new.ts": "new\n" });
// The delegation stays active during the move and must not own the checkout being moved.
const counting = desk.at("work", "counting");
desk.git(harbor, "worktree", "add", "-q", "-b", "counting", counting, "main");
laptop.put(laptop.at("page"), {
  "serve.cjs": "require('http').createServer((q, r) => r.end('from the laptop')).listen(0, '127.0.0.1');\n",
  "serve.cmd": `@"${process.execPath}" "%~dp0serve.cjs"\r\n`,
});

// A project that only Desk has. Both reach its repository at the same address.
const orchard = desk.repository("orchard", { "trees.txt": "apple\n" });
desk.git(orchard, "clone", "-q", "--bare", orchard, desk.at("remote", "orchard.git"));
desk.git(desk.at("remote", "orchard.git"), "update-server-info");
const hub = createServer(({ url }, answer) => {
  readFile(join(desk.at("remote"), new URL(url, "http://hub").pathname), (missing, data) => answer.writeHead(missing ? 404 : 200).end(data));
});
await new Promise((go) => hub.listen(0, "127.0.0.1", go));
desk.git(orchard, "remote", "add", "origin", `http://127.0.0.1:${hub.address().port}/orchard.git`);
desk.put(orchard, { "trees.txt": "apple\npear\n", "notes.txt": "new\n" });

const read = (server, thread) => server.call("orchestration.getThreadProjection", { threadId: thread });
const until = async (what, look) => {
  const began = Date.now();
  for (;;) {
    const found = await look();
    if (found) return found;
    if (Date.now() - began > 60_000) throw new Error(`${what} does not happen.`);
    await new Promise((go) => setTimeout(go, 100));
  }
};

const heard = (chat) => chat.turnItems.filter((item) => item.type === "assistant_message").map((item) => item.text);
const state = (dir) => ({
  branch: desk.git(dir, "branch", "--show-current"),
  head: desk.git(dir, "rev-parse", "HEAD"),
  index: desk.git(dir, "ls-files", "--stage", "-z"),
  untracked: desk.git(dir, "ls-files", "--others", "--exclude-standard", "-z").split("\0").filter(Boolean)
    .map((path) => [path, readFileSync(join(dir, path))]),
  diff: desk.git(dir, "diff"),
});

/** What a test of the app left on both computers. */
async function looksRight(here, away, thread, expected) {
  const stayed = await read(here, thread);
  if (process.env.ONLY && !stayed.thread.handoff) return;
  assert.equal(stayed.thread.handoff?.state, "departed");
  const moved = await read(away, stayed.thread.handoff.threadId);
  assert.ok(!heard(stayed).some((text) => text.includes("Go on there")), "Desk took the message after the move");
  assert.ok(heard(moved).some((text) => text.includes("Go on there")), "Laptop did not take it");
  assert.deepEqual(state(moved.thread.worktreePath), expected);
  console.log(`${thread}: Laptop has the commits and changes of Desk.`);
}

let code = 1;
const servers = [];
try {
  servers.push(await serve(desk, program), await serve(laptop, program));
  const [here, away] = servers;
  const other = JSON.stringify([{ name: "laptop", host: "127.0.0.1", port: Number(new URL(away.url).port) }]);
  writeFileSync(desk.at("others.json"), other);
  await here.project("harbor", harbor);
  await away.project("harbor", there);
  const rests = (server, thread) => async () => (await read(server, thread)).runs.some((run) => run.status === "completed");

  await here.chat("moves", "harbor", "Make the list faster", { ...codex, branch: "faster" });
  await here.say("moves", "Remember the number 42");
  await until("The first answer", rests(here, "moves"));

  await here.project("orchard", orchard);
  await here.chat("travels", "orchard", "Plant another tree", codex);
  await here.say("travels", "Remember the number 42");
  await until("The second answer", rests(here, "travels"));

  const { environment } = await away.call("server.getConfig", {});
  await here.chat("gives", "harbor", "Give work away", { ...codex, branch: "counting", worktree: counting });
  const task = { task: "Hold on", title: "Count the orchards", target: { environmentId: environment.environmentId } };
  await here.say("gives", `Use delegate_task ${JSON.stringify(task)}`);
  await until("The task", async () => (await read(here, "gives")).subagents.length > 0);

  await away.chat("serves", "harbor", "Look at the page", codex);
  await away.call("terminal.open", { threadId: "serves", terminalId: "default", cwd: there });
  await away.call("terminal.write", { threadId: "serves", terminalId: "default", data: "..\\..\\page\\serve.cmd\r" });

  const before = { harbor: state(harbor), orchard: state(orchard) };

  // The host of the tests has no network of its own, so this looks at the opened port for them.
  const looked = new Set();
  const look = setInterval(async () => {
    const { messages } = await read(away, "serves");
    for (const { text } of messages) {
      const [, address] = /^Look (?:again )?at (http\S+)$/.exec(text) ?? [];
      if (!address || looked.has(text)) continue;
      looked.add(text);
      const page = await fetch(address).then((answer) => answer.text(), () => "nothing");
      await away.say("serves", `It says: ${page}`, { dispatchMode: { type: "queue_after_active" } });
    }
  }, 300);

  const env = { ...here.env, VANISH_REPLAY: "1" };
  code = await test("MachinesLive.test.tsx", { url: `${here.url},${away.url}`, env }, process.env.ONLY ? ["--filter", process.env.ONLY] : []);
  clearInterval(look);

  if (code === 0) {
    await looksRight(here, away, "moves", before.harbor);
    // The new clone itself has main checked out, so the worktree of the thread is on no branch.
    await looksRight(here, away, "travels", { ...before.orchard, branch: "" });
  }
} finally {
  hub.close();
  await Promise.all(servers.map((server) => server.stop()));
}
process.exit(code);
