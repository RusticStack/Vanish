import type { Turn } from "./build";

const answer = `### Done

I added \`clamp\` next to \`sum\` in [src/math.ts](src/math.ts:12) and the tests pass.

- Reads the manifest first
- Asks before it writes
- Streams a terminal result

\`\`\`ts
export function clamp(value: number, low: number, high: number) {
  return Math.min(high, Math.max(low, value)); // 12 -> 10
}
\`\`\`

| Step | Tool | Result |
| --- | --- | ---: |
| Read | \`read\` | 1 file |
| Edit | \`edit\` | +4 lines |
| Test | \`execute\` | 12 passed |

> The old helper stays until the next release. See the [notes](https://example.com/notes).`;

const diff = `@@ -8,3 +8,7 @@
 export function sum(values: number[]) {
   return values.reduce((a, b) => a + b, 0);
 }
+
+export function clamp(value: number, low: number, high: number) {
+  return Math.min(high, Math.max(low, value));
+}
`;

/** Every kind of step, all finished. */
export const showcase: Turn[] = [
  {
    user: "Add `clamp` next to `sum` and run the tests.",
    seconds: 8,
    steps: [
      { think: "The helper belongs beside sum. The tests of that file run on their own." },
      { find: "export function sum", hits: [["src/math.ts", 8, "export function sum(values: number[]) {"]] },
      { todo: [["Read the manifest", "completed"], ["Add clamp", "completed"], ["Run the tests", "running"]] },
      { edit: "src/math.ts", diff, added: 4, removed: 0 },
      { run: "bun test src/math.test.ts", output: "\u001b[32m✓\u001b[0m clamp keeps a value inside its limits\n\u001b[32m✓\u001b[0m clamp takes equal limits\n\n 12 pass\n 0 fail", exitCode: 0 },
      { web: "javascript clamp proposal", hits: [["Math.clamp proposal", "https://github.com/tc39/proposal-math-clamp"]] },
      { say: answer },
    ],
  },
  {
    user: "Now use it in the volume slider.",
    seconds: 64,
    steps: [
      { say: "The slider clamps by hand in two places. I replace both." },
      { edit: "src/volume.ts", added: 2, removed: 6 },
      { run: "bun test", output: "error: volume.test.ts: expected 100, got 101", exitCode: 1 },
      { say: "One test expected the old upper limit of 101. That was the bug you saw last week, so I changed the test." },
    ],
  },
];

/** A turn in progress. */
export const running: Turn[] = [
  ...showcase.slice(0, 1),
  {
    user: "The upload test fails about once in ten runs. Find out why.",
    status: "running",
    steps: [
      { say: "I run it until it fails, with the log on." },
      { run: "bun test upload --rerun-each 20", output: "run 1 ok\nrun 2 ok", running: true },
    ],
  },
];

export const failed: Turn[] = [
  {
    user: "Seed the database with sample orchards.",
    status: "failed",
    steps: [{ run: "bun run seed", output: "connect ECONNREFUSED 127.0.0.1:5432", exitCode: 1 }],
  },
];

/** Rows of every kind that is not a step: the stand-in for the native part adds them. */
export const events: Turn[] = [{ user: "Show every kind of event.", steps: [{ say: "Here they are." }] }];
