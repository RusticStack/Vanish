// Search over titles and messages. Rust ranks and cuts the excerpts; this shows them.
import { computed, effect, List, signal, Storage, Text, untracked, View } from "nsh";
import { Button, cx, focusRing, Icon, Spinner } from "../../ui";
import { openThread } from "./actions";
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

function Hit(props: { hit: SearchHit }) {
  return (
    <View
      class={cx("my-0.5 min-h-9 justify-center gap-0.5 rounded-md px-2.5 py-1.5 hover:bg-sidebar-hover", focusRing)}
      role="button"
      focusable
      accessible
      accessibilityLabel={props.hit.title}
      accessibilityValue={{ text: props.hit.projectTitle ?? "No project" }}
      onPress={() => {
        recentSearches.add(untracked(text));
        openThread({ server: props.hit.server, thread: props.hit.thread });
      }}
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
  const hits = computed(() => sidebarData().search(text()));
  const messages = () => sidebarData().messages();
  effect(() => {
    const words = text();
    untracked(() => sidebarData().lookUp(words));
  });
  return (
    <View class="min-h-0 flex-1">
      <List
        each={hits()}
        keyExtractor={(hit) => `${hit.server}/${hit.thread}`}
        estimatedItemSize={52}
        class="min-h-0 flex-1"
        contentClass="px-2 pb-2"
        accessibilityLabel="Search results"
        empty={() => (
          <View class="px-4 py-3">
            {messages() === "searching" ? null : <Text class="text-xs text-sidebar-muted-foreground">No threads found</Text>}
          </View>
        )}
      >
        {(hit) => <Hit hit={hit()} />}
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
