// The rows of a chat in a list that opens at its end, follows it, and stays where the reader is.
import { cleanup, computed, effect, List, onMount, reduceMotion, signal, View, type ListRef } from "nsh";
import { chatKey, setting } from "../../shell/api";
import { Earlier, Lines } from "./edges";
import { Row } from "./Row";
import { once, type ChatView } from "./view";

/** This close to the end, new content keeps the end in view. */
const NEAR = 40;
/** Room above a row that was jumped to. */
const ABOVE = 24;

export const widths = { comfortable: "max-w-184", wide: "max-w-[1152px]", full: "max-w-none" } as const;

/** Where the reader was in each chat, while the app runs; none means at the end. */
const places = new Map<string, { row: string; offset: number }>();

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

  const place = async () => {
    if (measuring || !list) return;
    measuring = true;
    const at = await list.measureScrollPosition();
    measuring = false;
    const row = at && view.rows.keys()[at.index];
    if (!row) return;
    first.set(row);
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

  const start = id === null ? undefined : places.get(id);
  const startAt = start ? once(view.rows.keys).indexOf(start.row) : -1;
  onMount(() => {
    if (start && startAt >= 0) list?.scrollToIndex({ index: startAt, viewOffset: -start.offset, animated: false });
    props.onReady({ away, first, toEnd });
  });
  // The run of the user's own new message is followed wherever the reader was.
  const newest = computed(() => view.state().runningRun ?? null);
  let known = once(newest);
  effect(() => {
    const run = newest();
    if (run === known) return;
    known = run;
    if (run && once(() => view.state().sentHere)) toEnd();
  });

  return (
    <List
      ref={(node: ListRef) => (list = node)}
      each={view.rows.keys()}
      keyExtractor={(key) => key}
      class="flex-1"
      contentClass={view.embedded ? "px-3" : "px-3 sm:px-12"}
      estimatedItemSize={90}
      fadingEdgeLength={{ start: 24, end: 0 }}
      initialScrollAtEnd={startAt < 0}
      initialScrollIndex={startAt < 0 ? undefined : startAt}
      maintainVisibleContentPosition={held() ? undefined : { autoscrollToBottomThreshold: NEAR, animated: view.state().working && !reduceMotion() }}
      header={<Earlier view={view} />}
      footer={<Lines view={view} />}
      loadMoreAtStartThreshold={2}
      onLoadMoreAtStart={() => {
        const now = once(view.state);
        if (now.hasEarlier && !now.loadingEarlier && now.earlierError == null) view.feed.loadEarlier();
      }}
      onScroll={(event) => {
        offset = event.offset.y;
        shown = event.size.height;
        content = event.contentSize.height;
        settle();
      }}
      onContentSizeChange={(event) => {
        content = event.size.height;
        if (shown > 0) settle();
      }}
      role="log"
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
