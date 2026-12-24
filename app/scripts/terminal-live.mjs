// Runs the live tests of the terminal, workflows and usage against the real server:
// node scripts/terminal-live.mjs <vanish program> <empty folder> [megabytes a program prints] [areas]
import { createWriteStream } from "node:fs";
import { once } from "node:events";
import { join } from "node:path";
import { serve, test, world } from "./live-world.mjs";

const [program, folder, megabytes = "100", areas = "terminal,workflows,usage"] = process.argv.slice(2);
if (!program || !folder) throw new Error("terminal-live.mjs <vanish program> <empty folder> [megabytes] [areas]");
const place = world(folder);

// Blocks of 64 KB, as a build writes them. `type` writes line by line, and then the console of
// Windows alone needs minutes.
const PRINT = `import { openSync, readSync, writeSync } from "node:fs";
const file = openSync("big.txt"), block = Buffer.alloc(65536);
for (let n; (n = readSync(file, block)) > 0; ) for (let at = 0; at < n; ) at += writeSync(1, block, at, n - at);
`;
const demo = place.repository("demo", { "README.md": "# demo\n", "print.mjs": PRINT, "serve.mjs": "setInterval(() => {}, 1000);\n", ".gitignore": "big.txt\n" });
const big = createWriteStream(join(demo, "big.txt"));
for (let written = 0, n = 0; written < Number(megabytes) * 1024 * 1024; ) {
  let text = "";
  for (let i = 0; i < 2000; i += 1) text += `${String((n += 1)).padStart(8)} a line of a build log, about eighty characters wide, no color\r\n`;
  written += text.length;
  if (!big.write(text)) await once(big, "drain");
}
big.end("THE-END\r\n");
await once(big, "finish");

// Invented transcripts of an account that was never asked for its files.
const DAY = 86_400_000;
const turn = (day, n) => {
  const input = 2000 + day * 300;
  const usage = { input_tokens: input, output_tokens: 900 + n * 100, cache_read_input_tokens: input * 9, cache_creation_input_tokens: input / 2 };
  const message = { id: `message-${day}-${n}`, model: n % 3 ? "claude-sonnet-5-6" : "claude-haiku-5-5", usage };
  return JSON.stringify({ type: "assistant", timestamp: new Date(Date.now() - day * DAY - n * 600_000).toISOString(), requestId: `request-${day}-${n}`, sessionId: "one", message });
};
const turns = Array.from({ length: 20 }, (_, day) => Array.from({ length: 6 }, (_, n) => turn(day, n))).flat();
place.put(place.at("home", ".claude"), { "projects/demo/one.jsonl": turns.join("\n") + "\n" });

let failed = 0;
const server = await serve(place, program);
try {
  await server.project("demo", demo);
  await server.chat("chat", "demo", "Terminal chat");
  const serveAction = { id: "serve", name: "Serve", command: "node serve.mjs", icon: "play", runOnWorktreeCreate: false, stopOnSettle: true };
  await server.call("server.updateSettings", { patch: { workflowsEnabled: true, defaultProjectScripts: [serveAction] } });
  // Only a real platform hands letters to the terminal.
  const platform = ["--target", process.platform === "win32" ? "windows" : "linux", "--headless"];
  for (const area of areas.split(",")) failed += (await test(`src/features/${area}/live.test.tsx`, server, area === "terminal" ? platform : [])) === 0 ? 0 : 1;
} finally {
  await server.stop();
}
process.exit(failed);
