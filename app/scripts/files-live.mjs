// Runs FilesLive.test.tsx against the real server: node scripts/files-live.mjs <vanish program> <empty folder>
// ONLY=<words> runs the tests with these words. NSH names the nsh program.
import { randomBytes } from "node:crypto";
import { existsSync, readFileSync, watch, writeFileSync } from "node:fs";
import { serve, test, world } from "./live-world.mjs";

const [program, folder] = process.argv.slice(2);
if (!program || !folder) throw new Error("files-live.mjs <vanish program> <empty folder>");
const here = world(folder);
// Long enough that files change while the agent still works.
here.env.VANISH_REPLAY_PAUSE = "400";
const { at, git, put, repository } = here;
const wait = (ms) => new Promise((go) => setTimeout(go, ms));

const code = (name, lines) => Array.from({ length: lines }, (_, i) => `export const ${name}${i} = (value: number) => value * ${i} + 1; // line ${i + 1}\n`).join("");
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAIAAAACUFjqAAAAEklEQVR4nGP4z8CAB+GTG8HSALfKY52fTcuYAAAAAElFTkSuQmCC";

const example = (name) => readFileSync(new URL(`../ext/vanish-native/src/files/invented/${name}`, import.meta.url));
/** A second of a deep tone. */
const tone = () => {
  const samples = Buffer.from(Array.from({ length: 8000 }, (_, i) => 128 + Math.round(60 * Math.sin(i / 12))));
  const head = Buffer.alloc(44);
  head.write("RIFF", 0);
  head.writeUInt32LE(36 + samples.length, 4);
  head.write("WAVEfmt ", 8);
  for (const [value, place, size] of [[16, 16, 4], [1, 20, 2], [1, 22, 2], [8000, 24, 4], [8000, 28, 4], [1, 32, 2], [8, 34, 2]]) head.writeUIntLE(value, place, size);
  head.write("data", 36);
  head.writeUInt32LE(samples.length, 40);
  return Buffer.concat([head, samples]);
};

const harbor = repository("harbor", {
  ".gitignore": "dist/\n",
  "README.md": "# Harbor\n\nWhat the board shows.\n\n- [ ] Draw the map\n- [x] List the berths\n\n![Logo](assets/logo.png)\n",
  "assets/logo.png": Buffer.from(PNG, "base64"),
  "data/tides.csv": "station,height\n" + Array.from({ length: 2000 }, (_, i) => `station ${i},${i % 7}\n`).join(""),
  "data/raw.bin": randomBytes(4000),
  "docs/notes.md": "One\nTwo\nThree\n",
  "docs/arrival.mmd": "flowchart LR\n  Ship --> Berth\n  Berth --> Unload\n",
  "more/release.zip": example("release.zip"),
  "more/private.zip": example("private.zip"),
  "more/harbor.sqlite": example("harbor.sqlite"),
  "more/tides.ipynb": example("tides.ipynb"),
  "more/horn.wav": tone(),
  "more/letters.ttf": readFileSync(new URL("../assets/fonts/Inter-Regular.ttf", import.meta.url)),
  "src/deep/only/inner.ts": code("inner", 5),
  "src/berths.ts": code("berth", 60),
  "src/tides.ts": code("tide", 40),
  "src/large.ts": code("large", 12_500),
  "logs.txt": code("log", 120_000),
});
put(harbor, { "dist/out.js": "built();\n" });
git(harbor, "checkout", "-qb", "work");
put(harbor, { "src/tides.ts": code("tide", 44), "src/moon.ts": "export const needle = 28;\n" });
git(harbor, "add", "src");
git(harbor, "commit", "-qm", "Count the days of the moon");
put(harbor, { "src/berths.ts": code("berth", 60).replace("berth30", "berthThirty"), "docs/new.md": "New\n" });

const wide = repository("wide", Object.fromEntries(Array.from({ length: 500 }, (_, i) => [`src/part${i % 20}/file${i}.ts`, code(`f${i}x`, 120)])));
put(wide, Object.fromEntries(Array.from({ length: 500 }, (_, i) => [`src/part${i % 20}/file${i}.ts`, code(`f${i}x`, 120).split("\n").map((line, n) => (n >= 10 && n < 60 ? line.replace("value * ", "value + ") : line)).join("\n")])));

const agent = repository("agent", { "signal.txt": "\n", "src/a.ts": code("a", 30), "src/b.ts": code("b", 30) });
put(at("work", "plain"), { "notes.txt": "notes\n" });

const server = await serve(here, program);
let result = 1;
try {
  /** A turn that writes files while it runs, as an agent does. */
  const turn = async (chat, folder, files, about = "", more = {}) => {
    await server.say(chat, "Write the files. ".repeat(12) + about, more);
    // The state before the turn is kept first, which takes a while on a busy computer.
    await wait(2500);
    put(folder, files);
  };
  await server.call("server.updateSettings", { patch: { checkpointsEnabled: true } });
  for (const [name, dir] of [["harbor", harbor], ["wide", wide], ["agent", agent], ["plain", at("work", "plain")]]) await server.project(name, dir);
  await server.chat("thread-harbor", "harbor", "Work in harbor", { branch: "work" });
  await server.chat("thread-wide", "wide", "Work in many files", { branch: "main" });
  await server.chat("thread-plain", "plain", "Work in a plain folder");
  await server.chat("thread-agent", "agent", "Work with an agent", { branch: "main", model: "showcase" });
  // The file it names lies in another project.
  const moon = { version: 1, contextId: "c1", kind: "mention", label: "moon.ts", path: "src/moon.ts" };
  await turn("thread-agent", agent, { "src/a.ts": code("a", 33), "src/c.ts": code("c", 4) }, "[moon.ts](vanish-context://v1/mention/c1)", {
    attachments: [await server.file("queue.log", "12:04:31 queue started\n12:04:33 job 118 failed\n")],
    context: { version: 1, records: [moon] },
  });
  await wait(12_000);

  // What the app writes into a file here asks for something to happen outside of it.
  const signal = `${agent}/signal.txt`;
  let done = "";
  const changes = watch(agent, (_event, file) => {
    if ((file && file !== "signal.txt") || !existsSync(signal)) return;
    const asked = readFileSync(signal, "utf8").trim();
    if (asked === done) return;
    done = asked;
    if (asked === "run") void turn("thread-agent", agent, { "src/b.ts": code("b", 90), "src/d.ts": code("d", 9), "src/e.ts": code("e", 9) });
    if (asked === "disk") {
      writeFileSync(`${agent}/src/a.ts`, "// another program was here\n" + readFileSync(`${agent}/src/a.ts`, "utf8"));
      void server.chat("thread-written", "agent", "Outside edit finished");
    }
    if (asked === "tail") {
      const log = `${harbor}/logs.txt`;
      writeFileSync(log, readFileSync(log, "utf8").replace("line 120000", "line 120001"));
      void server.chat("thread-tail", "agent", "Last line changed");
    }
  });
  console.log(`server ${server.url}, process ${server.pid}`);
  try {
    result = await test("FilesLive.test.tsx", server, process.env.ONLY ? ["--filter", process.env.ONLY] : []);
  } finally {
    changes.close();
  }

  const read = (...path) => (existsSync(at("work", ...path)) ? readFileSync(at("work", ...path), "utf8") : null);
  console.log(JSON.stringify({ berths: read("harbor", "src", "berths.ts")?.slice(0, 60), readme: read("harbor", "README.md"), a: read("agent", "src", "a.ts")?.slice(0, 90), signal: read("agent", "signal.txt") }, null, 1));
} finally {
  await server.stop();
}
process.exit(result);
