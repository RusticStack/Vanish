// Search over titles and messages. Rust ranks and cuts the excerpts; this shows them.
import { computed, effect, linkedSignal, List, signal, Storage, Text, untracked, View, type ListRef } from "nsh";
import { Button, cx, focusRing, Icon, onPhone, phone, Spinner } from "../../ui";
import { openHit as open } from "./actions";
import { ago } from "./clock";
import { sidebarData, type SearchHit } from "./data";
import { ProjectBadge } from "./project-badge";

const text = signal("");
export const query = () => text();
export const setQuery = text.set;

const KEY = "vanish.searches";
const LIMIT = 8;
const recent = signal<readonly string[]>([]);
void Storage.getItem(KEY)
  .then((stored) => {
    const list: unknown = stored ? JSON.parse(stored) : [];
    if (Array.isArray(list) && untracked(recent).length === 0) recent.set(list.filter((item): item is string => typeof item === "string"));
  })
  .catch((error) => console.warn("recent searches could not be read", error));

function keep(list: readonly string[]) {
  recent.set(list);
  void Storage.setItem(KEY, JSON.stringify(list)).catch((error) => console.warn("recent searches could not be saved", error));
}

// The hit Enter opens; other words start at the first again.
const picked = linkedSignal(() => (text(), 0));
let hits: readonly SearchHit[] = [];
let results: ListRef | null = null;

const openHit = (hit: SearchHit) => {
  recentSearches.add(untracked(text));
  open(hit);
};

export function pickBy(by: 1 | -1) {
  if (hits.length === 0) return;
  const index = (untracked(picked) + by + hits.length) % hits.length;
  picked.set(index);
  results?.scrollToIndex({ index, animated: false });
}

export function openPicked() {
  const hit = hits[untracked(picked)];
  if (hit) openHit(hit);
  else recentSearches.add(untracked(text));
}

const focused = signal(false);
let leaving: number | null = null;
/** For the views around the field and around the recent searches: going from one to the other
 *  keeps them open. */
export const searchFocus = {
  onFocusIn: () => {
    if (leaving !== null) clearTimeout(leaving);
    leaving = null;
    focused.set(true);
  },
  onFocusOut: () => {
    leaving = setTimeout(() => focused.set(false), 100);
  },
};

export const recentSearches = {
  list: () => recent(),
  add: (words: string) => {
    const kept = words.trim();
    if (kept) keep([kept, ...untracked(recent).filter((item) => item !== kept)].slice(0, LIMIT));
  },
  clear: () => keep([]),
};

function Hit(props: { hit: SearchHit; picked: boolean }) {
  return (
    <View
      class={cx("my-0.5 min-h-9 justify-center gap-0.5 rounded-md px-2.5 py-1.5 hover:bg-sidebar-hover", phone("min-h-14 px-4 active:bg-sidebar-active"), props.picked && "bg-sidebar-hover", focusRing)}
      role="button"
      focusable
      accessible
      accessibilityLabel={props.hit.title}
      accessibilityValue={{ text: props.hit.projectTitle ?? "No project" }}
      accessibilityState={{ selected: props.picked }}
      onPress={() => openHit(props.hit)}
    >
      <View class="min-h-5 flex-row items-center gap-1.5">
        <If when={props.hit.projectTitle} else={<Icon name="message-square" size="sm" tone="sidebar-muted" />}>
          {(title) => <ProjectBadge project={props.hit.project} title={title()} />}
        </If>
        <Text class={cx("min-w-0 flex-1 truncate text-sm", props.hit.settled ? "text-sidebar-muted-foreground" : "text-sidebar-foreground")}>{props.hit.title}</Text>
        <If when={props.hit.pullRequest != null}><Text class="text-xs text-sidebar-muted-foreground">{`#${props.hit.pullRequest}`}</Text></If>
        <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{props.hit.time == null ? "" : ago(props.hit.time, Date.now())}</Text>
      </View>
      <If when={props.hit.excerpt.length > 0}>
        <Text class="truncate text-xs text-sidebar-muted-foreground">
          <Each of={props.hit.excerpt} key={(_, index) => index}>
            {(part) => <Text class={part().hit ? "font-semibold text-sidebar-foreground" : ""}>{part().text}</Text>}
          </Each>
        </Text>
      </If>
    </View>
  );
}

export function SearchResults() {
  const found = computed(() => (hits = sidebarData().search(text())));
  const messages = () => sidebarData().messages();
  effect(() => {
    const words = text();
    untracked(() => sidebarData().lookUp(words));
  });
  return (
    <View class="min-h-0 flex-1">
      <List
        keyboardShouldPersistTaps="handled"
        ref={(list) => (results = list)}
        each={found()}
        keyExtractor={(hit) => `${hit.server}/${hit.thread}`}
        estimatedItemSize={52}
        class="min-h-0 flex-1"
        contentClass={onPhone() ? "px-1 pb-4 pt-2" : "px-2 pb-2"}
        accessibilityLabel="Search results"
        empty={() => (
          <View class="px-4 py-3">
            {messages() === "searching" ? null : <Text class="text-xs text-sidebar-muted-foreground">No threads found</Text>}
          </View>
        )}
      >
        {(hit, index) => <Hit hit={hit()} picked={index() === picked()} />}
      </List>
      <If when={messages() === "searching"}>
        <View class="flex-row items-center gap-2 px-4 py-2">
          <Spinner size="xs" tone="sidebar-muted" label="Searching" />
          <Text class="text-xs text-sidebar-muted-foreground">Searching thread messages…</Text>
        </View>
      </If>
      <If when={messages() === "failed"}><Text class="px-4 py-2 text-xs text-destructive-foreground">Couldn't search thread messages</Text></If>
    </View>
  );
}

export function RecentSearches() {
  return (
    <If when={focused() && text() === "" && recent().length > 0}>
      <View class="px-2 pb-2" role="group" accessibilityLabel="Recent searches" {...searchFocus}>
        <Each of={recent()} key={(words) => words}>
          {(words) => <Button variant="ghost-muted" size="compact" class="justify-start" icon="clock" label={words()} onPress={() => text.set(words())} />}
        </Each>
        <Button variant="ghost-muted" size="compact" class="justify-start" label="Clear search history" onPress={recentSearches.clear} />
      </View>
    </If>
  );
}
