// Which invented chat a thread of the fixtures shows.
import { effect, untracked } from "nsh";
import { ChatFeed, Live } from "vanish-native";
import type { FixtureClient } from "../../../fixtures";
import { client, type ChatRef } from "../../../shell/api";
import { chatOf, type Turn } from "./build";
import { longChat } from "./long";
import { events } from "./events";
import { failed, running, showcase } from "./showcase";

const chats: Record<string, () => readonly Turn[]> = {
  queue: () => showcase,
  limits: () => events,
  flaky: () => running,
  seed: () => failed,
  docs: () => longChat(700),
  notes: () => [],
};

export const sampleOf = (chat: ChatRef) => chatOf((chats[chat.thread] ?? chats.queue)!());

const workspace: Record<string, readonly Turn[]> = {
  queue: [{
    user: "Refactor the event queue so a retry never delivers the same event twice.",
    steps: [
      { run: "bun test src/queue.test.ts", output: "A retried event was delivered twice.", exitCode: 1 },
      { edit: "src/queue.ts", added: 2, removed: 1, diff: "@@ -18,2 +18,3 @@\n-  await deliver(event);\n+  if (!await claim(event.id)) return;\n+  await deliver(event);\n }" },
      { run: "bun test src/queue.test.ts", output: "12 tests passed, including duplicate delivery and retry.", exitCode: 0 },
      { say: "The worker now claims each event by ID before delivery. A second worker that sees the same ID skips it.\n\nAll 12 queue tests passed, including the new retry test." },
    ],
  }],
  limits: [{ user: "Add rate limits to the public routes.", steps: [{ say: "The limiter needs a counter for each route. Please review the migration and the changes to the request handler." }] }],
  theme: [{ user: "Why does the sidebar flicker on resize?", steps: [{ say: "The sidebar changes size twice. I need one detail before I adjust the layout." }] }],
  docs: [{ user: "Write the setup guide.", steps: [{ say: "I added the development commands and the required environment variables to the README." }] }],
  flaky: running.slice(-1),
  seed: failed,
};

export function sampleFeed(chat: ChatRef) {
  if (!Live.inSample()) return ChatFeed.sample(sampleOf(chat));
  const start = workspace[chat.thread] ?? [];
  const messages = () => (client() as FixtureClient).sampleMessages(chat);
  const show = (sent: readonly string[]) => chatOf([...start, ...sent.map((user) => ({
    user, seconds: 1, steps: [{ say: "This is a sample reply. Your message stayed on this phone." }],
  }))]);
  let seen = untracked(messages);
  const feed = ChatFeed.sample(show(seen));
  effect(() => {
    const sent = messages();
    if (sent !== seen) {
      seen = sent;
      feed.updateSample(show(sent));
    }
  });
  return feed;
}
