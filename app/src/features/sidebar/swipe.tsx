// What a finger does to a row of the list, as the settings say: without another choice it settles
// the thread to the left and asks until when to snooze it to the right. The menu of a long press
// has all of it as well.
import { computed, createAnimatedValue, effect, reduceMotion, signal, untracked, View, windowSize, type JSX, type PanEvent } from "nsh";
import { Haptics } from "nsh/mobile";
import { setting, type ChatRef } from "../../shell/api";
import type { SwipeAction } from "../../shell/settings";
import { cx, Icon, Menu, type IconName } from "../../ui";
import { act } from "./actions";
import type { ThreadRow } from "./data";
import { snoozeEntries } from "./menus";

interface Side {
  icon: IconName;
  tint: string;
  verb: "settle" | "unsettle" | "wake" | "snooze" | "pin" | "unpin" | "markUnread";
}

const chatOf = (row: ThreadRow): ChatRef => ({ server: row.server, thread: row.thread });

/** Null when the action is not for this thread. */
function side(row: ThreadRow, action: SwipeAction): Side | null {
  switch (action) {
    case "settle":
      if (row.section === "snoozed") return { icon: "alarm-clock-off", tint: "bg-primary", verb: "wake" };
      if (row.section === "settled") return { icon: "undo-2", tint: "bg-primary", verb: "unsettle" };
      return { icon: "circle-check", tint: "bg-primary", verb: "settle" };
    case "snooze":
      return row.section !== "snoozed" && row.section !== "settled" && row.canSnooze ? { icon: "alarm-clock", tint: "bg-muted-foreground", verb: "snooze" } : null;
    case "pin":
      if (row.section === "snoozed" || row.section === "settled") return null;
      return row.pinned ? { icon: "pin-off", tint: "bg-muted-foreground", verb: "unpin" } : { icon: "pin", tint: "bg-muted-foreground", verb: "pin" };
    case "unread":
      return { icon: "mail-open", tint: "bg-muted-foreground", verb: "markUnread" };
    case "none":
      return null;
  }
}
const left = (row: ThreadRow) => side(row, setting("swipeLeft"));
const right = (row: ThreadRow) => side(row, setting("swipeRight"));
/** The row stays where it is, or comes back from below the others. */
const stays = new Set<Side["verb"]>(["pin", "unpin", "markUnread"]);

/** The thread a swipe asks about. */
const asked = signal<{ chat: ChatRef; woke: boolean } | null>(null);

/** Asks until when, once for the whole list: a row may be another one by the time of the answer. */
export function SnoozeSheet() {
  let last: ReturnType<typeof asked> = null;
  const about = computed(() => (last = asked() ?? last));
  return (
    <Menu
      open={asked() !== null}
      onOpenChange={(open) => !open && asked.set(null)}
      items={about() ? snoozeEntries([about()!.chat], about()!.woke) : []}
      trigger={<View class="absolute size-0" />}
    />
  );
}

/** How far a finger has to go, and how fast it may do so sooner. */
const FAR = 96;
const FLING = 900;
const FLIGHT = 160;

export function Swipe(props: { id: string; row: ThreadRow; children: JSX.Element }) {
  const x = createAnimatedValue(0);
  // The row is used again for another thread.
  effect(() => {
    void props.id;
    x.set(0);
  });
  const width = () => untracked(windowSize).width;
  // A side without an action gives way a little.
  const shift = computed(() => x.interpolate({ inputRange: [-width(), 0, width()], outputRange: [left(props.row) ? -width() : -24, 0, right(props.row) ? width() : 24] }));
  const back = () => {
    if (untracked(reduceMotion)) x.set(0);
    else void x.spring(0, { stiffness: 320, damping: 32 });
  };
  const end = async (event: PanEvent) => {
    const { row, id } = untracked(() => ({ row: props.row, id: props.id }));
    const moved = event.translation.x;
    const side = untracked(() => (moved < 0 ? left(row) : right(row)));
    const fast = Math.abs(event.velocity.x) > FLING && Math.sign(event.velocity.x) === Math.sign(moved) && Math.abs(moved) > 32;
    if (event.cancelled || !side || !(fast || Math.abs(moved) > Math.max(FAR, width() * 0.4))) return back();
    Haptics.impact("light");
    if (side.verb === "snooze") {
      asked.set({ chat: chatOf(row), woke: row.status === "woke" });
      return back();
    }
    if (stays.has(side.verb)) {
      void act([chatOf(row)], { verb: side.verb });
      return back();
    }
    if (!untracked(reduceMotion)) await x.timing(Math.sign(moved) * width(), { duration: FLIGHT });
    await act([chatOf(row)], { verb: side.verb });
    if (untracked(() => props.id) === id) back();
  };
  return (
    <View class="overflow-hidden" pan={{ x }} panActivation={{ activeOffsetX: 14, failOffsetY: 10 }} onPanEnd={(event) => void end(event)}>
      <If when={left(props.row)}>{(side) => <Behind side={side()} class="items-end" opacity={x.interpolate({ inputRange: [-8, 0], outputRange: [1, 0] })} />}</If>
      <If when={right(props.row)}>{(side) => <Behind side={side()} class="items-start" opacity={x.interpolate({ inputRange: [0, 8], outputRange: [0, 1] })} />}</If>
      <View class="bg-background" style={{ transform: [{ translateX: shift() }] }}>
        {props.children}
      </View>
    </View>
  );
}

function Behind(props: { side: Side; class: string; opacity: ReturnType<ReturnType<typeof createAnimatedValue>["interpolate"]> }) {
  return (
    <View class={cx("pointer-events-none absolute inset-x-0 inset-y-0.5 justify-center rounded-2xl px-6", props.side.tint, props.class)} style={{ opacity: props.opacity }}>
      <Icon name={props.side.icon} size="lg" tone="primary-foreground" />
    </View>
  );
}
