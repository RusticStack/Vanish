// Records what the TypeScript terminal code does for the same input, into the JSON files beside
// this script. Run from anywhere with Node 22.18 or later:
//   node record.mjs <path to apps/server>
// Lengths over 200 UTF-16 units are recorded as { units, head, tail }.
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const server = path.resolve(process.argv[2] ?? path.join(here, "../../../../../apps/server"));
const require = createRequire(path.join(server, "package.json"));
const load = (file) => import(pathToFileURL(file).href);
const dependency = (name) => load(require.resolve(name));

const Manager = await load(path.join(server, "src/terminal/Manager.ts"));
const Contracts = await load(path.join(server, "../../packages/contracts/src/terminal.ts"));
const Effect = await dependency("effect/Effect");
const NodeServices = await dependency("@effect/platform-node/NodeServices");
const ProcessRunner = await load(path.join(server, "src/processRunner.ts"));
const Layer = await dependency("effect/Layer");
const { SpawnExecutableResolution } = await load(
  path.join(server, "../../packages/shared/src/shell.ts"),
);

// A small seeded generator, so that a rerun writes the same files.
let seed = 0x5eed;
const random = (bound) => {
  seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
  return Math.floor((seed / 0x100000000) * bound);
};
const pick = (list) => list[random(list.length)];

const E = "\x1b";
const ST = E + "\\";
const TEXT = ["a", "hello ", "\r\n", "\n", "\t", "中文", "👩‍👩‍👧", "é", "e\u0301", "\u00a0", "😀"];
const SEQUENCES = [
  "[31m", "[0m", "[6n", "[c", "[>c", "[=c", "[?6n", "[5n", "[0n", "[12;40R", "[?1;2c",
  "[>0;276;0c", "[?2004h", "[?1049h", "[?1049l", "[H", "[2J", "[22J", "[?u", "[>1u", "[=0;1u",
  "[<u", "[?25$p", "[4$p", "[?2026$y", "[18t", "[8;24;80t", "[>q", "[ q", "[!p", "[?1;1;0S",
  "]0;title\x07", "]10;?\x07", "]10;#abc\x07", "]11;rgb:0000/0000/0000" + ST, "]4;1;?\x07",
  "]4;1;#fff\x07", "]52;c;?\x07", "]8;;http://x" + ST, "]104\x07", "]12;?" + ST,
  "P$qm" + ST, "P+q544e" + ST, "P1$r0m" + ST, "P>|x" + ST, "Pq#0;sixel" + ST, "_Gi=1,a=q" + ST,
  "^pm" + ST, "Xsos" + ST, "Z", "c", "(B", "#8", "7", "8", "=", ">", "%G",
].map((s) => E + s);
const PIECES = [
  E, E + "[", E + "]", E + "P", E + "_", "[", "]", "P", "\\", ";", "?", "$", "1", "n", " ",
  "\x18", "\x1a", "\x07", "\x05", "\x08", "\r", "\x00", "\x9b", "\x9d", "\x90", "\x98", "\x9c",
  "\x9e", "\x9f", "\x84", "\x85", "\x9a", "\ufeff",
];
const C1 = ["\x9b6n", "\x9b31m", "\x9bc", "\x9d10;?\x07", "\x9d0;t\x9c", "\x90$qm\x9c", "\x9a"];
const token = () => {
  const kind = random(10);
  if (kind < 3) return pick(TEXT);
  if (kind < 7) return pick(SEQUENCES);
  if (kind < 9) return pick(PIECES);
  return pick(C1);
};
const text = (tokens) => Array.from({ length: tokens }, token).join("");

// Chunks never split a code point: both decoders hold an incomplete UTF-8 sequence back.
const split = (value, cuts) => {
  const points = Array.from(value);
  const chunks = [];
  let from = 0;
  for (const cut of [...cuts, points.length]) {
    if (cut > from) chunks.push(points.slice(from, cut).join(""));
    from = Math.max(from, cut);
  }
  return chunks;
};

const brief = (value) =>
  value.length > 200
    ? { units: value.length, head: value.slice(0, 20), tail: value.slice(-20) }
    : value;

const sanitize = (chunks) => {
  let pending = "";
  return chunks.map((chunk) => {
    const omitted = [];
    const data = typeof chunk === "string" ? chunk : chunk.repeat.repeat(chunk.times);
    const result = Manager.sanitizeTerminalHistoryChunk(pending, data, omitted);
    pending = result.pendingControlSequence;
    return [brief(result.visibleText), brief(String(pending)), brief(omitted.join(""))];
  });
};

const sanitizer = [];
const addSanitizer = (chunks) => sanitizer.push({ chunks, steps: sanitize(chunks) });

// Every sequence, whole, split in two at every point, and one code point at a time.
for (const sequence of [...SEQUENCES, ...C1]) {
  const value = `a${sequence}中`;
  const length = Array.from(value).length;
  addSanitizer([value]);
  for (let cut = 1; cut < length; cut++) addSanitizer(split(value, [cut]));
  addSanitizer(Array.from(value));
}
// Controls inside a sequence, cancels, restarts and unfinished ends.
for (const value of [
  E + "[3\r1m", E + "[3\x071m", E + "[31\x18m", E + "[31\x1am", E + "[3" + E + "[6n",
  E + "]0;a\x18b", E + "]0;a" + E + "[6n", E + "P$q\x07m" + ST, E + "(\x18B", E + "[6\x00n",
  "plain " + E, "plain " + E + "[?2004", "plain " + E + "]0;unfinished", E + "]0;t" + E,
  E + E + "[6n", E + "\r[6n", "中" + E + "[2J文" + E + "[6n👩‍👩‍👧",
]) {
  addSanitizer([value]);
  addSanitizer(Array.from(value));
}
// Random streams with random chunking.
for (let i = 0; i < 1500; i++) {
  const value = text(1 + random(14));
  const length = Array.from(value).length;
  const cuts = Array.from({ length: random(5) }, () => random(length + 1)).sort((a, b) => a - b);
  addSanitizer(split(value, cuts));
}
// Sequences longer than what is held back.
for (const introducer of [E + "]0;", E + "P", E + "[", E + "_"]) {
  const body = introducer === E + "[" ? ";" : "x";
  addSanitizer(["a", introducer, { repeat: body, times: 600_000 }, "tail\x07after" + E + "[6n"]);
  addSanitizer([introducer, { repeat: body, times: 300_000 }, { repeat: body, times: 300_000 }, ST + "b"]);
}

const retain = [];
for (let i = 0; i < 1200; i++) {
  const history = text(random(16));
  const maxBytes = random(Buffer.byteLength(history) + 6);
  const kept = Contracts.retainTerminalSnapshotHistory(history, maxBytes);
  retain.push({
    history,
    maxBytes,
    kept: kept.history,
    state: kept.historySequenceState ?? null,
    after: Contracts.terminalSequenceStateAfter(0, history),
  });
}

const bounded = [];
for (let i = 0; i < 600; i++) {
  const maxLines = 1 + random(6);
  const maxBytes = 1 + random(80);
  const history = new Manager.BoundedTerminalHistory(maxLines, "", maxBytes);
  const steps = [];
  for (let step = 0; step < 1 + random(8); step++) {
    if (random(12) === 0) {
      history.clear();
      steps.push({ append: null, value: history.value() });
    } else {
      const append = text(random(8));
      history.append(append);
      steps.push({ append, value: history.value() });
    }
  }
  bounded.push({ maxLines, maxBytes, steps });
}

// The manager, for what only shows through it: what a restored history becomes, what a
// snapshot carries while a sequence is unfinished, and what a clear asks to be replayed.
class FakeProcess {
  data = new Set();
  exit = new Set();
  constructor(pid) {
    this.pid = pid;
  }
  write() {}
  resize() {}
  kill() {
    for (const listener of this.exit) listener({ exitCode: 0, signal: null });
  }
  onData(listener) {
    this.data.add(listener);
    return () => this.data.delete(listener);
  }
  onExit(listener) {
    this.exit.add(listener);
    return () => this.exit.delete(listener);
  }
}

const settle = Effect.promise(() => new Promise((resolve) => setTimeout(resolve, 2)));

const neutralizeCases = [];
for (let i = 0; i < 250; i++) neutralizeCases.push(text(1 + random(20)));
neutralizeCases.push(
  "plain text\n",
  E + "[?1049hfull screen",
  E + "[?47;1049h" + E + "[?25l",
  E + "[?1049h" + E + "[?1049l done\n",
  E + "[?1047h" + E + "cafter",
  E + "[31mred\n".repeat(30),
);

const pendingCases = [];
for (const value of [
  E, E + "[", E + "[?20", E + "[3\r1", E + "]0;ti", E + "]0;ti" + E, E + "]10;?", E + "]10;#ab",
  E + "]4;1;?", E + "P$q", E + "Pq#0", E + "_Gi=1", E + "^pm", E + "Xsos", E + "(", E + "#",
  "\x9b6", "\x9d0;t", "\x90q", E + "]8;;" + "u".repeat(5000), E + "[" + ";".repeat(5000),
]) {
  pendingCases.push("x\n" + value);
}
for (let i = 0; i < 80; i++) {
  pendingCases.push(text(random(8)) + pick([E, E + "[1;", E + "]2;a", E + "P1", "\x9b", "\x9d1", E + "("]));
}

const restored = [];
const unfinished = [];
const root = fs.mkdtempSync(path.join(os.tmpdir(), "vanish-terminal-fixtures-"));
const scenario = Effect.gen(function* () {
  let nextPid = 4_000_000;
  let spawned;
  const manager = yield* Manager.makeWithOptions({
    logsDir: root,
    historyLineLimit: 20,
    historyByteLimit: 400,
    ptyAdapter: {
      spawn: () => Effect.sync(() => (spawned = new FakeProcess(nextPid++))),
    },
    processTable: Effect.succeed([]),
    processKillGraceMs: 1,
    env: {},
  }).pipe(Effect.provideService(SpawnExecutableResolution, (command) => command));
  const open = (threadId) =>
    manager.open({ threadId, terminalId: "term-1", cwd: root, cols: 80, rows: 24 });
  const file = (threadId) =>
    path.join(root, `terminal_${Buffer.from(threadId).toString("base64url")}.log`);

  let number = 0;
  for (const history of neutralizeCases) {
    const threadId = `n${number++}`;
    fs.writeFileSync(file(threadId), history);
    const snapshot = yield* open(threadId);
    restored.push({ history, restored: snapshot.history });
    yield* manager.close({ threadId });
  }

  for (const output of pendingCases) {
    const threadId = `p${number++}`;
    yield* open(threadId);
    let cleared = null;
    const stop = yield* manager.subscribe((event) =>
      Effect.sync(() => {
        if (event.type === "cleared") cleared = event.pendingControlSequence ?? "";
      }),
    );
    spawned.data.forEach((listener) => listener(output));
    yield* settle;
    const snapshot = (supportsSnapshotSequenceState) =>
      Effect.gen(function* () {
        let seen;
        const end = yield* manager.observeStream(
          { threadId, terminalId: "term-1", supportsSnapshotSequenceState },
          (event) => Effect.sync(() => (seen ??= event.snapshot)),
        );
        end();
        return seen;
      });
    const plain = yield* snapshot(false);
    const stated = yield* snapshot(true);
    yield* manager.clear({ threadId, terminalId: "term-1" });
    unfinished.push({
      output,
      history: plain.history,
      statedHistory: stated.history,
      state: stated.historySequenceState ?? null,
      replay: cleared,
    });
    stop();
    yield* manager.close({ threadId });
  }
});

await Effect.runPromise(
  Effect.scoped(scenario).pipe(
    Effect.provide(ProcessRunner.layer.pipe(Layer.provideMerge(NodeServices.layer))),
  ),
);
fs.rmSync(root, { recursive: true, force: true });

for (const [name, value] of Object.entries({ sanitizer, retain, bounded, restored, unfinished })) {
  const lines = value.map((entry) => JSON.stringify(entry));
  fs.writeFileSync(path.join(here, `${name}.json`), `[\n${lines.join(",\n")}\n]\n`);
  console.log(name, value.length);
}
