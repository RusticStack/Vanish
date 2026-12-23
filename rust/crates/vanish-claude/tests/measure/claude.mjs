// Stands in for the claude program while measuring the worker: notes its command line, prints a
// recorded turn and waits for its input to end. It does not speak the control protocol.
import { readFileSync, writeFileSync } from "node:fs";

if (process.env.FAKE_ARGS) writeFileSync(process.env.FAKE_ARGS, JSON.stringify(process.argv.slice(2)));
const recorded = readFileSync(process.env.FAKE_MESSAGES, "utf8")
  .split("\n")
  .filter(Boolean)
  .map((line) => JSON.parse(line))
  .filter((entry) => entry.type === "emit_inbound" && entry.frame.type !== "permission.request");
for (const { frame } of recorded) process.stdout.write(`${JSON.stringify(frame)}\n`);
process.stdin.resume();
process.stdin.on("end", () => process.exit(0));
