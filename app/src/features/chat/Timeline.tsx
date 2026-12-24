// The rows of a chat in a list that opens at its end, follows it, and stays where the reader is.
import { cleanup, computed, effect, List, reduceMotion, signal, View, type ListRef } from "nsh";
import { chatKey, setting } from "../../shell/api";
import { keyContext } from "../../shell/keys/context";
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
const places = new Map<string, { row: string; offset: number }>();

// By then the rows around a place are measured.
const SETTLED = 1000;

export interface Position {
  /** The reader is away from the end. */
  away: () => boolean;
  /** The key of the first row in view. */
  first: () => string | null;
  toEnd: () => void;
}

export function Timeline(props: { view: ChatView; onReady: (position: Position) => void }) {
  const view = props.view;
  const id = view.chat ? chatKey(view.chat) : null;
  let list: ListRef | null = null;

  const away = signal(false);
  const first = signal<string | null>(null);
  // Set while something opens near the end: the end moves away and must not be followed.
  const held = signal<{ height: number } | null>(null);
  let offset = 0;
  let shown = 0;
  let content = 0;
  let measuring = false;
  // It scrolled on while it was measured.
  let stale = false;

  const start = id === null ? undefined : places.get(id);
  const startAt = start ? once(view.rows.keys).indexOf(start.row) : -1;
  // The way back to where the reader was. A row that is not measured yet counts as its estimate, so
  // the list lands wrong when the place is further into it: asked again until all is measured.
  let back = start && startAt >= 0 ? { ...start, seen: 0 } : null;
  const hidden = signal(back !== null);
  let asked = false;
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
      if (row !== back.row || Math.abs(at.offset - back.offset) > 1) goBack(list);
      else if (++back.seen > 1) hidden.set(false);
      return;
    }
    if (id === null) return;
    if (once(away)) places.set(id, { row, offset: at.offset });
    else places.delete(id);
  };
  const settle = () => {
    const left = content - offset - shown;
    away.set(left > NEAR);
    const hold = once(held);
    // Further away than NEAR the list follows nothing. Something that closed leaves the end where it was.
    if (hold && (left > NEAR || content < hold.height)) held.set(null);
    void place();
  };

  const toEnd = () => {
    held.set(null);
    list?.scrollToEnd({ animated: !reduceMotion() });
  };
  view.hold = () => held.set({ height: content });
  view.goTo = (key) => {
    const index = once(view.rows.keys).indexOf(key);
    if (index < 0) return;
    held.set({ height: 0 });
    list?.scrollToIndex({ index, viewOffset: ABOVE, animated: !reduceMotion() });
  };
  cleanup(() => {
    view.hold = () => {};
    view.goTo = () => {};
  });

  props.onReady({ away, first, toEnd });
  // A message sent from here is followed wherever the reader was.
  const newest = computed(() => view.state().lastPrompt ?? null);
  let known = once(newest);
  effect(() => {
    const prompt = newest();
    if (prompt === known) return;
    known = prompt;
    if (prompt && once(() => keyContext("composerFocus"))) toEnd();
  });

  return (
    <List
      ref={(node: ListRef) => {
        list = node;
        goBack(node);
      }}
      each={view.rows.keys()}
      keyExtractor={(key) => key}
      class={cx("flex-1", hidden() && "opacity-0")}
      contentClass={view.embedded ? "px-3" : "px-3 sm:px-12"}
      estimatedItemSize={90}
      fadingEdgeLength={{ start: 24, end: 0 }}
      initialScrollAtEnd={startAt < 0}
      initialScrollIndex={startAt < 0 ? undefined : startAt}
      maintainVisibleContentPosition={held() ? undefined : { autoscrollToBottomThreshold: NEAR, animated: view.state().working && !reduceMotion() }}
      header={<Head view={view} />}
      footer={<Foot view={view} />}
      loadMoreAtStartThreshold={2}
      onLoadMoreAtStart={() => {
        const now = once(view.state);
        if (now.hasEarlier && !now.loadingEarlier && now.earlierError == null) view.feed.loadEarlier();
      }}
      onScroll={(event) => {
        // Neither the way back nor a row that was measured: the reader scrolled.
        if (back && !asked && event.contentSize.height === content && event.offset.y !== offset) arrived();
        asked = false;
        offset = event.offset.y;
        shown = event.size.height;
        content = event.contentSize.height;
        settle();
      }}
      onContentSizeChange={(event) => {
        content = event.size.height;
        if (shown > 0) settle();
      }}
      accessibilityLabel="Conversation"
      testID="chat-rows"
    >
      {(key) => (
        <View class={`mx-auto w-full ${widths[setting("chatWidth")]}`}>
          <Row view={view} row={view.rows.row(key())} />
        </View>
      )}
    </List>
  );
}
