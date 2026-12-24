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
    const label = body.data.spoken;
    return label.length > LONGEST_STEP ? `${label.slice(0, LONGEST_STEP)}…` : label;
  }
  return null;
}

/** The messages an agent writes on the way, as they are read out. */
function messageOf(view: ChatView, id: string): string | null {
  const text = view.feed.text(id) ?? "";
  const plain = TextView.plainText(TextView.parse(text.slice(0, LONGEST))).trim();
  return plain ? `Vanish: ${plain}${text.length > LONGEST ? " More in the thread." : ""}` : null;
}

/** What changes after the chat opened is said; how it stood then is not. */
export function announceTo(view: ChatView) {
  let quietUntil = 0;
  let before: { turn: ChatState["turn"]; of: ChatState["turnOf"]; said: ChatState["lastSaid"] } | null = null;
  // A turn goes on; its end is said once. The run is null until it is known.
  let underway = false;
  let run: string | null = null;

  /** The word for how the turn stands, when that is news. */
  const news = (turn: ChatState["turn"], of: ChatState["turnOf"], same: boolean): string | null => {
    if (turn === "needsApproval" || turn === "needsInput") {
      underway = true;
      return same ? null : words[turn];
    }
    const started = !underway || (run !== null && of !== run);
    const ended = underway;
    underway = turn === "working";
    run = underway ? (of ?? null) : null;
    if (turn === "working") return started ? words.working : null;
    return turn && ended ? words[turn] : null;
  };

  effect(() => {
    const { loaded, live, turn, turnOf, lastSaid } = view.state();
    // A copy from the last time is behind: what it lacks already happened.
    if (!loaded || !live) return;
    const was = before;
    before = { turn, of: turnOf, said: lastSaid };
    const word = news(turn, turnOf, was?.turn === turn && was?.of === turnOf);
    if (!was) return;
    const message = underway && lastSaid && lastSaid !== was.said && once(() => setting("screenReaderAnnouncements")) !== "status" ? once(() => messageOf(view, lastSaid)) : null;
    if (message) {
      // In one go, or the second would be read before the first.
      const text = !word ? message : /[.!?:…]$/.test(message) ? `${message} ${word}` : `${message}. ${word}`;
      quietUntil = Date.now() + Math.min(MOST, Math.max(PAUSE, text.length * PER_CHARACTER));
      announce(text);
    } else if (word) {
      quietUntil = Math.max(quietUntil, Date.now() + PAUSE);
      announce(word);
    }
  });

  const step = computed(() => (setting("screenReaderAnnouncements") === "everything" ? stepOf(view) : null));
  let said = once(step);
  let timer: number | null = null;
  effect(() => {
    const now = step();
    if (timer !== null) clearTimeout(timer);
    timer = null;
    // After a pause the same step is said again.
    if (now === null) said = null;
    if (now === null || now === said) return;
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
