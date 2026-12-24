import type { Turn } from "./build";

const ANSWERS = [
  `The queue kept the message, but the run that should pick it up had already ended.

I moved the check into \`claim_next\`, so a message that arrives while a run ends starts the next one:

\`\`\`rust
pub fn claim_next(&mut self, now: Instant) -> Option<Claim> {
    let entry = self.waiting.front()?;
    if entry.not_before > now {
        return None;
    }
    self.waiting.pop_front().map(Claim::from)
}
\`\`\`

Two things to know:

- A steer still goes to the running turn.
- The order of queued messages does not change.`,
  `All 214 tests pass. The slow one was \`replays_a_long_chat\`: it read the whole file for every step.`,
  `Here is what each part costs now.

| Part | Before | After |
| --- | ---: | ---: |
| Open a chat | 412 ms | 38 ms |
| One token | 2.1 ms | 0.06 ms |
| Memory | 310 MB | 84 MB |

The rest is the font cache. It fills once per size, so a second chat opens faster than the first.`,
  `Done. [src/queue.rs](src/queue.rs:41) holds the new check, and **nothing else** calls it yet.

1. Merge this.
2. Then remove \`drain_all\` from [src/worker.rs](src/worker.rs:120).
3. The old flag can go once the last client is updated.

> The flag is read in one more place: the settings page.`,
];

/** `count` turns as a working day has them. */
export function longChat(count: number): Turn[] {
  const turns: Turn[] = [];
  for (let at = 0; at < count; at++) {
    turns.push({
      user: at % 3 === 0 ? `Why does message ${at} wait when nothing runs? Look at the queue first, then at the worker.` : `Go on with part ${at}.`,
      seconds: 20 + (at % 9) * 17,
      steps: [
        { think: "The queue is read when a run ends. If the message arrives in between, nobody looks again." },
        { run: "cargo test -p vanish-core queue", output: "running 14 tests\ntest result: ok. 14 passed", exitCode: 0 },
        { edit: "src/queue.rs", added: 6, removed: 2, diff: "@@ -38,4 +38,8 @@\n-    self.waiting.pop_front()\n+    let entry = self.waiting.front()?;\n" },
        { say: ANSWERS[at % ANSWERS.length] },
      ],
    });
  }
  return turns;
}
