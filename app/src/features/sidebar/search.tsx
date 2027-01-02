// Search over titles and messages. Rust ranks and cuts the excerpts; this shows them.
import { cleanup, computed, effect, linkedSignal, List, signal, Storage, Text, untracked, View, type ListRef, type ViewRef } from "nsh";
import { client } from "../../shell/api";
import { Button, ContextMenu, cx, focusRing, Icon, Menu, onPhone, phone, providerLabels, scrollToNearest, Spinner } from "../../ui";
import { openHit as open, openProject } from "./actions";
import { ago } from "./clock";
import { serversOf, sidebarData, type ProjectEntry, type SearchHit } from "./data";
import { directoryEntries } from "./menus";
import { ProjectBadge } from "./project-badge";
import { trackRow } from "./places";
import { browse, compactList, showList } from "./state";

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

export function leaveList() {
  if (untracked(text)) text.set("");
  else showList(null);
}

type Result = { key: string; hit: SearchHit; project?: never } | { key: string; project: ProjectEntry; hit?: never };
const directory = computed(() => browse() === "projects");
// Keep the identity when message hits arrive or a chat moves in the list.
const picked = linkedSignal<string | null>(() => (text(), directory(), null));
const found = computed((): Result[] => {
  const words = text();
  if (!words.trim() && !directory()) return [];
  const data = sidebarData();
  const chats = directory() ? [] : data.search(words);
  const projects = new Map(data.projects().map((entry) => [entry.key, entry]));
  const keys = data.searchProjects(words);
  const matches = chats.length ? keys.slice(0, 3) : keys;
  const folders = matches.flatMap((id) => {
    const project = projects.get(id);
    return project ? [{ key: `project:${id}`, project }] : [];
  });
  const hits = chats.map((hit) => ({ key: `chat:${hit.server}/${hit.thread}`, hit }));
  return folders.some(({ project }) => project.title.toLowerCase() === words.trim().toLowerCase())
    ? [...folders, ...hits]
    : [...hits.slice(0, 3), ...folders, ...hits.slice(3)];
});
const pickedKey = computed(() => {
  const chosen = picked();
  return chosen && found().some((item) => item.key === chosen) ? chosen : found()[0]?.key;
});
const views = new Map<string, ViewRef>();

const select = (item: Result) => {
  picked.set(item.key);
  recentSearches.add(untracked(text));
  if (item.hit) open(item.hit);
  else openProject(item.project);
};

export function pickBy(by: 1 | -1) {
  const hits = untracked(found);
  if (hits.length === 0) return;
  const key = untracked(pickedKey);
  const index = (hits.findIndex((hit) => hit.key === key) + by + hits.length) % hits.length;
  picked.set(hits[index]!.key);
}

export function openPicked() {
  const key = untracked(pickedKey);
  const hit = untracked(found).find((item) => item.key === key);
  if (hit) select(hit);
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

const recentSearches = {
  list: () => recent(),
  add: (words: string) => {
    const kept = words.trim();
    if (kept) keep([kept, ...untracked(recent).filter((item) => item !== kept)].slice(0, LIMIT));
  },
  clear: () => keep([]),
};

export function hitContext(hit: SearchHit) {
  const hint = hit.project && sidebarData().project(hit.project)?.hint;
  return [hint || hit.projectTitle || "No project", hit.branch, hit.provider && providerLabels[hit.provider], client().connections().length > 1 && hit.serverLabel].filter(Boolean).join(" · ");
}

interface ResultProps {
  id: string;
  picked: boolean;
  onPress: () => void;
}

function Hit(props: ResultProps & { hit: SearchHit }) {
  const context = () => hitContext(props.hit);
  const ref = trackRow(views, () => props.id);
  return (
    <View
      ref={ref}
      class={cx("my-0.5 min-h-9 justify-center gap-0.5 rounded-md px-2.5 py-1.5 hover:bg-sidebar-hover", phone("min-h-14 px-4 active:bg-sidebar-active"), props.picked && "bg-sidebar-hover", focusRing)}
      role="button"
      focusable
      accessible
      accessibilityLabel={props.hit.title}
      accessibilityValue={{ text: context() }}
      accessibilityState={{ selected: props.picked }}
      onPress={props.onPress}
    >
      <View class="min-h-5 flex-row items-center gap-1.5">
        <If when={props.hit.projectTitle} else={<Icon name="message-square" size="sm" tone="sidebar-muted" />}>
          {(title) => <ProjectBadge project={props.hit.project} title={title()} />}
        </If>
        <Text class={cx("min-w-0 flex-1 truncate text-sm", props.hit.settled ? "text-sidebar-muted-foreground" : "text-sidebar-foreground")}>{props.hit.title}</Text>
        <If when={props.hit.pullRequest != null}><Text class="text-xs text-sidebar-muted-foreground">{`#${props.hit.pullRequest}`}</Text></If>
        <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{props.hit.time == null ? "" : ago(props.hit.time, Date.now())}</Text>
      </View>
      <Text class="text-xs text-sidebar-muted-foreground">{context()}</Text>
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

function ProjectResult(props: ResultProps & { project: ProjectEntry }) {
  const detail = (short = false) => {
    const n = props.project.chatCount;
    const size = n == null ? "" : n === 0 ? "Start a chat" : n === 1 ? "1 chat" : `${n} chats`;
    const count = short && props.project.hint && n ? String(n) : size;
    return [props.project.hint, count, ...serversOf(props.project)].filter(Boolean).join(" · ");
  };
  const ref = trackRow(views, () => props.id);
  return (
    <ContextMenu
      items={directoryEntries(props.project)}
      trigger={
        <View
          ref={ref}
          role="button" accessible focusable accessibilityLabel={props.project.title}
          accessibilityValue={{ text: ["Project", detail(), props.project.members[0]?.path].filter(Boolean).join(", ") }}
          accessibilityState={{ selected: props.picked }}
          class={cx("my-0.5 min-h-12 flex-row items-center gap-1.5 rounded-md py-1 pl-2.5 pr-1 hover:bg-sidebar-hover", phone("min-h-14 pl-4 active:bg-sidebar-active"), props.picked && "bg-sidebar-hover", focusRing)}
          onPress={props.onPress}
        >
          <ProjectBadge project={props.project.key} title={props.project.title} />
          <View class="min-w-0 flex-1 gap-0.5">
            <View class="flex-row items-center gap-1.5">
              <Text class="min-w-0 shrink truncate text-sm font-medium text-sidebar-foreground">{props.project.title}</Text>
              <If when={props.project.pinned}><Icon name="pin" size="xs" tone="sidebar-muted" /></If>
            </View>
            <Text class="text-xs text-sidebar-muted-foreground">{detail(compactList())}</Text>
          </View>
          <Menu
            align="end"
            items={directoryEntries(props.project)}
            trigger={<Button size="icon-xs" variant="ghost-muted" icon="ellipsis" hint={`Actions for ${props.project.title}`} />}
          />
        </View>
      }
    />
  );
}

export function SearchResults() {
  let results: ListRef | null = null;
  const messages = () => directory() ? "idle" : sidebarData().messages();
  effect(() => {
    const words = directory() ? "" : text();
    untracked(() => sidebarData().lookUp(words));
  });
  const position = computed(() => found().findIndex((item) => item.key === pickedKey()));
  effect(() => {
    text();
    const index = position();
    const key = pickedKey();
    if (!key || index < 0) return;
    const handle = requestAnimationFrame(() => {
      if (results) void scrollToNearest(results, index, views.get(key));
    });
    cleanup(() => cancelAnimationFrame(handle));
  });
  return (
    <View class="min-h-0 flex-1">
      <List
        keyboardShouldPersistTaps="handled"
        ref={(list) => (results = list)}
        each={found()}
        keyExtractor={(item) => item.key}
        estimatedItemSize={52}
        class="min-h-0 flex-1"
        contentClass={onPhone() ? "px-1 pb-4 pt-2" : "px-2 pb-2"}
        accessibilityLabel="Search results"
        empty={() => (
          <View class="px-4 py-3">
            <If when={messages() !== "searching"}><Text class="text-xs text-sidebar-muted-foreground">{directory() ? "No projects found" : "No matching projects or chats"}</Text></If>
          </View>
        )}
      >
        {(item) => (
          <If when={item().hit} else={
            <If when={item().project}>{(project) => <ProjectResult id={item().key} project={project()} picked={item().key === pickedKey()} onPress={() => select(item())} />}</If>
          }>
            {(hit) => <Hit id={item().key} hit={hit()} picked={item().key === pickedKey()} onPress={() => select(item())} />}
          </If>
        )}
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
    <If when={focused() && !browse() && text() === "" && recent().length > 0}>
      <View class="px-2 pb-2" role="group" accessibilityLabel="Recent searches" {...searchFocus}>
        <Each of={recent().slice(0, 3)} key={(words) => words}>
          {(words) => <Button variant="ghost-muted" size="compact" class="justify-start" icon="clock" label={words()} onPress={() => text.set(words())} />}
        </Each>
        <Button variant="ghost-muted" size="compact" class="justify-start" label="Clear search history" onPress={recentSearches.clear} />
      </View>
    </If>
  );
}
