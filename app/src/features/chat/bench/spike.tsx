import { computed, List, Text, View, type ListRef, type ViewRef } from "nsh";
import { Prose, type ChatFeed, type ChatRow } from "vanish-native";
import { liveList } from "../live";

function Row(props: { row: ChatRow; onToggle: (id: string) => void }) {
  const kind = computed(() => props.row.body.kind);
  const data = <T,>() => props.row.body.data as T;
  return (
    <View class="w-full max-w-184 self-center px-4 py-1">
      {kind() === "message" ? (
        <View class={data<{ fromUser: boolean }>().fromUser ? "self-end rounded-lg bg-message-surface px-3 py-2" : "w-full py-2"}>
          <Prose text={data<{ text: string }>().text} streaming={data<{ streaming: boolean }>().streaming} />
        </View>
      ) : kind() === "turnFold" ? (
        <View ref={(view) => folds.set(data<{ fold: string }>().fold, view as ViewRef)} role="button" class="border-b border-border py-2" onPress={() => props.onToggle(data<{ fold: string }>().fold)}>
          <Text class="text-sm text-muted-foreground">{data<{ label: string }>().label}</Text>
        </View>
      ) : (
        <Text class="text-sm text-muted-foreground">{JSON.stringify(props.row.body.data)}</Text>
      )}
    </View>
  );
}

/** The folds on screen, to see whether they stay where they are. */
export const folds = new Map<string, ViewRef>();

/** Where the list is, for the measurement. */
export const place = { offset: 0, height: 0, content: 0 };

export function Spike(props: { feed: ChatFeed; onList?: (list: ListRef | null) => void }) {
  const rows = liveList(props.feed);
  return (
    <List
      ref={(list) => props.onList?.(list)}
      class="flex-1"
      each={rows.keys() as string[]}
      keyExtractor={(key) => key}
      estimatedItemSize={90}
      alignment="bottom"
      maintainVisibleContentPosition={{ autoscrollToBottomThreshold: 40 }}
      accessibilityLabel="Messages"
      onScroll={(e) => {
        place.offset = e.offset.y;
        place.height = e.size.height;
        place.content = e.contentSize.height;
      }}
      onContentSizeChange={(e) => (place.content = e.size.height)}
    >
      {(key) => <Row row={rows.row(key())} onToggle={(id) => props.feed.toggle(id)} />}
    </List>
  );
}
