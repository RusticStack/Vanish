// Stands in for `claude` and `codex`: notes how it was started and answers from a plan.
// VANISH_FAKE names a folder with `plan.json`, a list with one step per start (the last repeats):
// { stdout, stderr, code, answer (for --output-last-message), hangs }. Starts go to `calls.jsonl`.
import { spawn } from "node:child_process";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { basename } from "node:path";

const folder = process.env.VANISH_FAKE;
const argv = process.argv.slice(2);
const after = (flag) => (argv.includes(flag) ? argv.indexOf(flag) + 1 : -1);
const [schema, answer] = [after("--output-schema"), after("--output-last-message")];
const answerFile = argv[answer];
const call = { argv, cwd: basename(process.cwd()) };
if (argv.includes("-p") || argv.at(-1) === "-") call.stdin = readFileSync(0, "utf8");
if (schema > 0) {
  call.schema = readFileSync(argv[schema], "utf8");
  argv[schema] = "<schema>";
}
if (answer > 0) argv[answer] = "<answer>";
const calls = `${folder}/calls.jsonl`;
let earlier = 0;
try {
  earlier = readFileSync(calls, "utf8").trimEnd().split("\n").length;
} catch {}
appendFileSync(calls, `${JSON.stringify(call)}\n`);

const plan = JSON.parse(readFileSync(`${folder}/plan.json`, "utf8"));
const step = plan[earlier] ?? plan.at(-1);
if (step.hangs) {
  // A helper of its own, which must not outlive it.
  const helper = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore" });
  writeFileSync(`${folder}/pids.json`, JSON.stringify([process.pid, helper.pid]));
  setInterval(() => {}, 1000);
} else {
  if (step.answer !== undefined) writeFileSync(answerFile, step.answer);
  process.stdout.write(step.stdout ?? "");
  process.stderr.write(step.stderr ?? "");
  process.exitCode = step.code ?? 0;
}
