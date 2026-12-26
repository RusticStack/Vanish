// The rows of a chat in a list that opens at its end, follows it, and stays where the reader is.
import { cleanup, computed, effect, List, reduceMotion, signal, View, type ListRef } from "nsh";
import { chatKey, setting } from "../../shell/api";
import { provideChatScroll } from "../../shell/chat-scroll";
import { cx } from "../../ui";
import { Foot, Head } from "./edges";
import { Row } from "./Row";
import { once, type ChatView } from "./view";
import { widths } from "./widths";

/** This close to the end, new content keeps the end in view. */
const NEAR = 40;
/** Room above a row that was jumped to. */
const ABOVE = 24;

/** Where the reader was in each chat, while the app runs; none means at the end. */
const places = new Map<string, { row: string; offset: number; y: number }>();

// By then the rows around a place are measured.
const SETTLED = 1000;
/** What of the old page stays in view when a page key turns it. */
const KEPT = 36;
/** A page key pressed again this soon goes on from where the last one leads. */
const HELD = 400;
/** The way to the end takes less than this. */
const ENDED = 500;

export interface Position {
  /** The reader is away from the end. */
  away: () => boolean;
  /** Nothing is below what is in view. */
  atEnd: () => boolean;
  /** The keys of the first and the last row in view. */
  inView: () => { first: string; last: string } | null;
  /** The key of the first row in view. */
  first: () => string | null;
  toEnd: () => void;
  /** One screen up or down. */
  page: (step: -1 | 1) => void;
  /** The first message, after everything before it is loaded. */
  toStart: () => void;
}

/** Where a chat opens for the first time: at its end, or at the last message, as the settings say. */
function lastMessage(view: ChatView) {
  if (!once(() => setting("openThreadsAtLastUserMessage"))) return undefined;
  const last = once(view.marks).at(-1);
  return last && { row: last.key, offset: 0, y: 0 };
}

export function Timeline(props: { view: ChatView; onReady: (position: Position | null) => void }) {
  const view = props.view;
  const id = chatKey(view.chat);
  let list: ListRef | null = null;

  const away = signal(false);
  const atEnd = signal(true);
  const inView = signal<{ first: string; last: string } | null>(null);
  const first = signal<string | null>(null);
  // Set while something opens near the end: the end moves away and must not be followed.
  const held = signal<{ height: number } | null>(null);
  let offset = 0;
  let shown = 0;
  let content = 0;
  // The content's height at the last scroll: rows that are measured move the offset as well.
  let scrolled = 0;
  let measuring = false;
  // It scrolled on while it was measured.
  let stale = false;

  const start = places.get(id) ?? lastMessage(view);
  const startAt = start ? once(view.rows.keys).indexOf(start.row) : -1;
  // Its row is folded away or gone: about there is better than at the end.
  const about = start && startAt < 0 ? start.y : null;
  // The way back to where the reader was. A row that is not measured yet counts as its estimate, so
  // the list lands wrong when the place is further into it: asked again until all is measured.
  let back = start && startAt >= 0 ? { ...start, seen: 0 } : null;
  const hidden = signal(back !== null);
  let asked = false;
  // Let initialScrollIndex land first. Two scrolls before the first measurement look like user input.
  const goBack = (node: ListRef) => {
    if (!back) return;
    asked = true;
    node.scrollToIndex({ index: startAt, viewOffset: -back.offset, animated: false });
  };
  const arrived = () => {
    back = null;
    hidden.set(false);
  };
  if (back) {
    const timer = setTimeout(arrived, SETTLED);
    cleanup(() => clearTimeout(timer));
  }

  const place = async () => {
    stale = true;
    if (measuring || !list) return;
    measuring = true;
    let at: Awaited<ReturnType<ListRef["measureScrollPosition"]>> = null;
    while (stale) {
      stale = false;
      at = await list.measureScrollPosition();
    }
    measuring = false;
    const row = at ? view.rows.keys()[at.index] : undefined;
    if (!at || !row) return;
    first.set(row);
    if (back) {
      const there = row === back.row && Math.abs(at.offset - back.offset) <= 1;
      // Too little comes after the place to bring it to the top: the end is as far as it goes.
      const atEnd = content - offset - shown <= 1 && once(view.rows.keys).indexOf(row) <= startAt;
      if (atEnd || (there && ++back.seen > 1)) hidden.set(false);
      if (!there) goBack(list);
      return;
    }
    if (once(away)) places.set(id, { row, offset: at.offset, y: offset });
    else places.delete(id);
  };
  const settle = () => {
    const left = content - offset - shown;
    away.set(left > NEAR);
    atEnd.set(left <= 1);
    const hold = once(held);
    // Further away than NEAR the list follows nothing. Something that closed leaves the end where it was.
    if (hold && (left > NEAR || content < hold.height)) held.set(null);
    void place();
  };

  // On the way to the first message, which may still have to be loaded.
  const climbing = signal(false);
  // A row that is measured on the way moves the end, and the list stops where it was.
  let ending: number | null = null;
  const stay = () => {
    if (ending !== null) clearTimeout(ending);
    ending = null;
  };
  cleanup(stay);
  const toEnd = () => {
    climbing.set(false);
    held.set(null);
    list?.scrollToEnd({ animated: !reduceMotion() });
    stay();
    ending = setTimeout(() => {
      ending = null;
      if (content - offset - shown > 1) list?.scrollToEnd({ animated: false });
    }, ENDED);
  };
  // Counted from the end: rows above change their height when they are measured.
  let aim = { rest: 0, time: 0 };
  const page = (step: -1 | 1) => {
    climbing.set(false);
    const last = Math.max(0, content - shown);
    const from = Date.now() - aim.time < HELD ? last - aim.rest : offset;
    const to = Math.max(0, Math.min(last, from + step * Math.max(KEPT, shown - KEPT)));
    aim = { rest: last - to, time: Date.now() };
    if (step > 0 && to >= last) toEnd();
    else {
      stay();
      held.set({ height: 0 });
      list?.scrollToOffset({ offset: to, animated: !reduceMotion() });
    }
  };
  let climbed = false;
  const toStart = () => {
    climbed = false;
    climbing.set(true);
  };
  effect(() => {
    if (!climbing()) return;
    const now = view.state();
    if (now.loadingEarlier) return;
    if (now.hasEarlier && !climbed) {
      climbed = true;
      view.feed.loadBackTo(null);
      return;
    }
    stay();
    held.set({ height: 0 });
    // An absolute offset drifts as earlier rows are measured. Leave room for the header above row 0.
    list?.scrollToIndex({ index: 0, viewOffset: shown, animated: !reduceMotion() });
    climbing.set(false);
  });
  view.hold = () => held.set({ height: content });
  view.goTo = (key, how) => {
    const index = once(view.rows.keys).indexOf(key);
    if (index < 0) return;
    climbing.set(false);
    stay();
    held.set({ height: 0 });
    list?.scrollToIndex({ index, viewOffset: how?.above ?? ABOVE, animated: how?.animated !== false && !reduceMotion() });
  };
  cleanup(() => {
    view.hold = () => {};
    view.goTo = () => {};
    props.onReady(null);
  });

  props.onReady({ away, atEnd, inView, first, toEnd, page, toStart });
  // The message field has the page keys while the user writes.
  provideChatScroll(view.chat, (to) => {
    if (to === "start") toStart();
    else if (to === "end") toEnd();
    else page(to === "pageUp" ? -1 : 1);
  });
  // A message sent from here is followed wherever the reader was.
  const sent = computed(() => view.state().sent ?? null);
  effect(() => {
    if (sent()) once(toEnd);
  });

  return (
    <List
      keyboardShouldPersistTaps="handled"
      ref={(node: ListRef) => {
        list = node;
      }}
      each={view.rows.keys()}
      keyExtractor={(key) => key}
      class={cx("flex-1", hidden() && "opacity-0")}
      contentClass={view.embedded ? "px-3" : "px-3 sm:px-12"}
      estimatedItemSize={90}
      fadingEdgeLength={{ start: 24, end: 0 }}
      initialScrollAtEnd={startAt < 0 && about === null}
      contentOffset={about === null ? undefined : { y: about }}
      initialScrollIndex={startAt < 0 ? undefined : startAt}
      maintainVisibleContentPosition={held() || view.finding() ? undefined : { autoscrollToBottomThreshold: NEAR, animated: view.state().working && !reduceMotion() }}
      header={<Head view={view} />}
      footer={<Foot view={view} />}
      loadMoreAtStartThreshold={2}
      onLoadMoreAtStart={() => {
        const now = once(view.state);
        if (now.hasEarlier && !now.loadingEarlier && now.earlierError == null && !once(view.found)) view.feed.loadEarlier();
      }}
      onViewableItemsChange={({ viewableItems }) => {
        const [first, last] = [viewableItems[0], viewableItems.at(-1)];
        inView.set(first && last ? { first: first.key, last: last.key } : null);
      }}
      onScroll={(event) => {
        // Neither the way back nor a row that was measured: the reader scrolled.
        const still = event.contentSize.height === scrolled;
        if (back && !asked && still && event.offset.y !== offset) arrived();
        asked = false;
        const step = still ? event.offset.y - offset : 0;
        const left = event.contentSize.height - event.offset.y - event.size.height;
        // Any step up lets go of the end, and coming back to it follows it again.
        if (step < 0) {
          stay();
          if (left > 1) held.set({ height: 0 });
        } else if (step > 0 && left <= 1 && once(held)) held.set(null);
        offset = event.offset.y;
        shown = event.size.height;
        content = scrolled = event.contentSize.height;
        settle();
      }}
      onContentSizeChange={(event) => {
        content = event.size.height;
        if (shown > 0) settle();
      }}
      accessibilityLabel="Conversation"
      testID="chat-rows"
    >
      {(key) => {
        const row = computed(() => view.rows.row(key()));
        return (
          <View class={`mx-auto w-full ${widths[setting("chatWidth")]}`}>
            <If when={row()}>{(shown) => <Row view={view} row={shown()} />}</If>
          </View>
        );
      }}
    </List>
  );
}
