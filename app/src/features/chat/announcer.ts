// Tells screen readers how the open chat stands.
import { announce, effect } from "nsh";
import { TextView } from "nsh/base";
import type { ChatState } from "vanish-native";
import { setting } from "../../shell/api";
import { once, type ChatView } from "./view";

const words: Record<NonNullable<ChatState["turn"]>, string> = {
  working: "Working",
  needsApproval: "Needs approval",
  needsInput: "Needs your input",
  done: "Done",
  failed: "Failed",
  stopped: "Stopped",
};
const LONGEST = 2000;

/** What changes after the chat opened is said; how it stood then is not. */
export function announceTo(view: ChatView) {
  let turn = once(() => view.state().turn ?? null);
  effect(() => {
    const now = view.state().turn ?? null;
    if (now === turn) return;
    turn = now;
    if (now) announce(words[now]);
  });
  let answer = once(() => view.state().lastAnswer ?? null);
  effect(() => {
    const now = view.state().lastAnswer ?? null;
    if (now === answer) return;
    answer = now;
    if (!now || once(() => setting("screenReaderAnnouncements")) === "status") return;
    const text = TextView.plainText(TextView.parse(view.feed.text(now) ?? "")).trim();
    if (text) announce(`Vanish: ${text.length > LONGEST ? `${text.slice(0, LONGEST)} More in the thread.` : text}`);
  });
}
