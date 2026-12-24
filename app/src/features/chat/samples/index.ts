// Which invented chat a thread of the fixtures shows.
import type { ChatRef } from "../../../shell/api";
import { chatOf } from "./build";
import { longChat } from "./long";
import { events } from "./events";
import { failed, running, showcase } from "./showcase";

const chats: Record<string, () => string> = {
  queue: () => chatOf(showcase),
  limits: () => chatOf(events),
  flaky: () => chatOf(running),
  seed: () => chatOf(failed),
  docs: () => chatOf(longChat(700)),
  notes: () => chatOf([]),
};

export const sampleOf = (chat: ChatRef) => (chats[chat.thread] ?? chats.queue)!();
