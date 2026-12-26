// The list over the composer: files after @, skills after $, commands after /.
import { computed, List, Overlay, signal, Text, untracked, View, type ListRef, type ViewRef } from "nsh";
import { cx, Icon, onPhone, phone, popupSurface, Spinner, type IconName } from "../../ui";
import type { Composing, Suggestion, SuggestionKind } from "./data";
import type { OpenTrigger } from "./field";

const ROW = onPhone() ? 48 : 32;
/** Above the keyboard of a phone there is less room. */
const SHOWN = onPhone() ? 5 : 9;
/** A search that takes longer says so. */
const SLOW = 150;

const icons: Record<SuggestionKind, IconName | null> = {
  file: "file",
  folder: "folder",
  thread: "message-square",
  model: "bot",
  skill: "sparkles",
  command: null,
  app: null,
};

const nothing = { "@": "Nothing found.", $: "No matching skill.", ":": "No matching skill.", "/": "No matching command." };

/** What the typed word finds, and which of it is highlighted. */
export function suggestions(data: () => Composing) {
  const trigger = signal<OpenTrigger | null>(null);
  const found = signal<readonly Suggestion[]>([]);
  const at = signal(0);
  const slow = signal(false);
  const answered = signal(false);
  let asked = 0;
  let list: ListRef | undefined;

  const close = () => {
    asked += 1;
    trigger.set(null);
    found.set([]);
    slow.set(false);
    answered.set(false);
  };
  /** Whether the answer is the one to the newest question. */
  const look = async ({ marker, query, atStart }: OpenTrigger) => {
    const mine = (asked += 1);
    const timer = setTimeout(() => {
      if (asked === mine) slow.set(true);
    }, SLOW);
    const answer = await data()
      .suggest(marker, query, atStart)
      .catch(() => []);
    clearTimeout(timer);
    if (asked !== mine) return false;
    slow.set(false);
    answered.set(true);
    found.set(answer);
    return true;
  };
  return {
    trigger,
    found,
    at,
    slow,
    close,
    open: computed(() => trigger() !== null && (found().length > 0 || slow() || answered())),
    /** With nothing to choose, the keys stay with the text. */
    choosing: computed(() => trigger() !== null && found().length > 0),
    list: (made: ListRef) => (list = made),
    async ask(next: OpenTrigger | null) {
      if (!next) {
        close();
        return;
      }
      trigger.set(next);
      if (await look(next)) at.set(0);
    },
    /** The skills are others now: an open list shows them, and what is highlighted stays so. */
    async refresh() {
      const now = untracked(trigger);
      if (!now || now.marker === "@") return;
      const held = untracked(found)[untracked(at)]?.id;
      if (await look(now)) at.set(Math.max(0, untracked(found).findIndex((item) => item.id === held)));
    },
    move(step: 1 | -1) {
      const count = untracked(found).length;
      if (count === 0) return;
      at.update((index) => (index + step + count) % count);
      list?.scrollToIndex({ index: untracked(at), animated: false, viewPosition: 0.5 });
    },
  };
}

type Suggestions = ReturnType<typeof suggestions>;

export function SuggestionList(props: { suggestions: Suggestions; anchor: ViewRef | null; width: number; onChoose: (suggestion: Suggestion) => void }) {
  const list = props.suggestions;
  return (
    <If when={list.open() && props.anchor !== null}>
      <Overlay anchor={props.anchor} placement="top" offset={6} margin={8} onPressOutside={list.close} class={cx(popupSurface, "p-1")} style={{ width: props.width }}>
        <If
          when={list.found().length > 0}
          else={
            <View class="h-8 flex-row items-center gap-2 px-2">
              <If when={list.slow()}><Spinner size="sm" tone="muted" /></If>
              <Text class="text-sm text-muted-foreground">{list.slow() ? "Searching…" : nothing[list.trigger()?.marker ?? "@"]}</Text>
            </View>
          }
        >
          <List
            keyboardShouldPersistTaps="handled"
            ref={list.list}
            each={list.found()}
            keyExtractor={(item) => item.id}
            estimatedItemSize={ROW}
            accessibilityLabel="Suggestions"
            testID="suggestions"
            style={{ height: Math.min(list.found().length, SHOWN) * ROW }}
          >
            {(item, index) => (
              <View
                class={cx("h-8 flex-row items-center gap-2 rounded-md px-2", phone("h-12 gap-3 px-3 active:bg-accent"), index() === list.at() && !onPhone() && "bg-accent", item().disabled && "opacity-64")}
                role="option"
                accessibilityLabel={item().label}
                accessibilityState={{ selected: index() === list.at(), disabled: item().disabled !== null }}
                onMouseMove={() => list.at.set(index())}
                focusable={false}
                onPress={() => {
                  if (!item().disabled) props.onChoose(item());
                }}
              >
                <If when={icons[item().kind]}>{(icon) => <Icon name={icon()} size="sm" />}</If>
                <Text class="shrink-0 truncate text-sm text-popover-foreground" style={{ maxWidth: "45%" }}>
                  {item().label}
                </Text>
                <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{item().disabled ?? item().detail ?? ""}</Text>
                <If when={item().badge}><Text class="shrink-0 text-xs text-muted-foreground">{item().badge}</Text></If>
              </View>
            )}
          </List>
        </If>
      </Overlay>
    </If>
  );
}
