// Runs FilesLive.test.tsx against the real server: node scripts/files-live.mjs <vanish program> <empty folder>
// ONLY=<words> runs the tests with these words. NSH names the nsh program.
import { randomBytes } from "node:crypto";
import { existsSync, readFileSync, watchFile, unwatchFile, writeFileSync } from "node:fs";
import { serve, test, world } from "./live-world.mjs";

const [program, folder] = process.argv.slice(2);
if (!program || !folder) throw new Error("files-live.mjs <vanish program> <empty folder>");
const here = world(folder);
const { at, git, put, repository } = here;
const wait = (ms) => new Promise((go) => setTimeout(go, ms));

const code = (name, lines) => Array.from({ length: lines }, (_, i) => `export const ${name}${i} = (value: number) => value * ${i} + 1; // line ${i + 1}\n`).join("");
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAIAAAACUFjqAAAAEklEQVR4nGP4z8CAB+GTG8HSALfKY52fTcuYAAAAAElFTkSuQmCC";

const harbor = repository("harbor", {
  ".gitignore": "dist/\n",
  "README.md": "# Harbor\n\nWhat the board shows.\n\n- [ ] Draw the map\n- [x] List the berths\n\n![Logo](assets/logo.png)\n",
  "assets/logo.png": Buffer.from(PNG, "base64"),
  "data/tides.csv": "station,height\n" + Array.from({ length: 2000 }, (_, i) => `station ${i},${i % 7}\n`).join(""),
  "data/raw.bin": randomBytes(4000),
  "docs/notes.md": "One\nTwo\nThree\n",
  "src/deep/only/inner.ts": code("inner", 5),
  "src/berths.ts": code("berth", 60),
  "src/tides.ts": code("tide", 40),
  "src/large.ts": code("large", 14_000),
  "logs.txt": code("log", 150_000),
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
  const turn = async (chat, folder, files) => {
    await server.say(chat, "Write the files. ".repeat(12));
    await wait(600);
    put(folder, files);
  };
  for (const [name, dir] of [["harbor", harbor], ["wide", wide], ["agent", agent], ["plain", at("work", "plain")]]) await server.project(name, dir);
  await server.chat("thread-harbor", "harbor", "Work in harbor", { branch: "work" });
  await server.chat("thread-wide", "wide", "Work in many files", { branch: "main" });
  await server.chat("thread-plain", "plain", "Work in a plain folder");
  await server.chat("thread-agent", "agent", "Work with an agent", { branch: "main", model: "slow" });
  await turn("thread-agent", agent, { "src/a.ts": code("a", 33), "src/c.ts": code("c", 4) });
  await wait(9_000);

  // What the app writes into a file here asks for something to happen outside of it.
  const signal = `${agent}/signal.txt`;
  let done = "";
  watchFile(signal, { interval: 100 }, () => {
    const asked = readFileSync(signal, "utf8").trim();
    if (asked === done) return;
    done = asked;
    if (asked.includes("run")) void turn("thread-agent", agent, { "src/b.ts": code("b", 90), "src/d.ts": code("d", 9), "src/e.ts": code("e", 9) });
    if (asked.includes("disk")) writeFileSync(`${agent}/src/a.ts`, "// another program was here\n" + readFileSync(`${agent}/src/a.ts`, "utf8"));
  });
  console.log(`server ${server.url}, process ${server.pid}`);
  result = await test("FilesLive.test.tsx", server.url, process.env.ONLY ? ["--filter", process.env.ONLY] : []);
  unwatchFile(signal);

  const read = (...path) => (existsSync(at("work", ...path)) ? readFileSync(at("work", ...path), "utf8") : null);
  console.log(JSON.stringify({ berths: read("harbor", "src", "berths.ts")?.slice(0, 60), readme: read("harbor", "README.md"), a: read("agent", "src", "a.ts")?.slice(0, 90), signal: read("agent", "signal.txt") }, null, 1));
} finally {
  await server.stop();
}
process.exit(result);
