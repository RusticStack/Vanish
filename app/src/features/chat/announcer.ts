// Tells screen readers how the open chat stands.
import { announce, cleanup, computed, effect } from "nsh";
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
const LONGEST_STEP = 120;
/** Steps come at most this often. */
const PAUSE = 2000;
/** What reading a message out takes, and the most a step waits for it. */
const PER_CHARACTER = 50;
const MOST = 15_000;
/** The step under way is one of the last rows. */
const LAST_ROWS = 3;

/** What the agent does now. */
function stepOf(view: ChatView): string | null {
  if (!view.state().working) return null;
  for (const key of view.rows.keys().slice(-LAST_ROWS).reverse()) {
    const body = view.rows.find(key)?.body;
    if (body?.kind === "thinking") return "Thinking";
    if (body?.kind !== "live" || !body.data.active) continue;
    const label = body.data.label;
    return label.length > LONGEST_STEP ? `${label.slice(0, LONGEST_STEP)}…` : label;
  }
  return null;
}

/** What changes after the chat opened is said; how it stood then is not. */
export function announceTo(view: ChatView) {
  let turn = once(() => view.state().turn ?? null);
  effect(() => {
    const now = view.state().turn ?? null;
    if (now === turn) return;
    turn = now;
    if (now) announce(words[now]);
  });
  let quietUntil = 0;
  let answer = once(() => view.state().lastAnswer ?? null);
  effect(() => {
    const now = view.state().lastAnswer ?? null;
    if (now === answer) return;
    answer = now;
    if (!now || once(() => setting("screenReaderAnnouncements")) === "status") return;
    const text = TextView.plainText(TextView.parse(view.feed.text(now) ?? "")).trim();
    if (text) quietUntil = Date.now() + Math.min(MOST, Math.max(PAUSE, text.length * PER_CHARACTER));
    if (text) announce(`Vanish: ${text.length > LONGEST ? `${text.slice(0, LONGEST)} More in the thread.` : text}`);
  });
  const step = computed(() => (setting("screenReaderAnnouncements") === "everything" ? stepOf(view) : null));
  let said = once(step);
  let timer: number | null = null;
  effect(() => {
    const now = step();
    if (now === null || now === said) return;
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => {
      said = now;
      quietUntil = Date.now() + PAUSE;
      announce(now);
    }, Math.max(0, quietUntil - Date.now()));
  });
  cleanup(() => {
    if (timer !== null) clearTimeout(timer);
  });
}
