// The list of projects and threads.
import { cleanup, computed, List, Text, untracked, View, type Bounds, type JSX, type ListRef } from "nsh";
import { focusWithin, registerRegion, setting } from "../../shell/api";
import { Button, onePage, onPhone, Skeleton } from "../../ui";
import { addProject } from "./add-project";
import { sidebarData } from "./data";
import { EmptyPlaces } from "./drag";
import { FileDropHint, listTakesFiles } from "./file-drop";
import { focusSearch, Header } from "./header";
import { useRowMotion } from "./motion";
import { UndoNotice } from "./undo-notice";
import { focusRows, listKeys, useReveal } from "./places";
import { RowView, shelfPush } from "./rows";
import { query, RecentSearches, SearchResults } from "./search";
import { SnoozeSheet } from "./swipe";
import { scoped, scopeTo, setView, useOptions } from "./state";

export { AgentNewsNotice } from "./agent-news";
export { ChatTitle, Crumb, titleTyped } from "./chat-title";
export { MachineWarningButton } from "./machine-warning";
export { chatEntries } from "./menus";
export { lastUndo } from "./undo";
export { UndoNotice } from "./undo-notice";

/** Why the list is empty, and the way out. */
function Nothing() {
  const empty = computed(() => sidebarData().summary().empty);
  const names = () => (scoped().length === 1 ? scoped()[0]!.title : "these projects");
  const words = () => {
    switch (empty()) {
      case "noProjects": return "No projects yet";
      case "noneActiveInScope": return `No active threads in ${names()}`;
      case "noneInScope": return `No threads in ${names()} yet`;
      case "noneOnServers": return "No threads on the selected servers";
      default: return "No threads yet";
    }
  };
  return (
    <View class="gap-2 px-2.5 py-3">
      <If when={empty() === "loading"} else={<Text class="text-xs text-sidebar-muted-foreground">{words()}</Text>}>
        <View class="gap-3" accessible accessibilityLabel="Loading threads">
          <Skeleton class="h-14 w-full" />
          <Skeleton class="h-14 w-full" />
          <Skeleton class="h-14 w-full" />
        </View>
      </If>
      <If when={empty() === "noProjects"}><Button variant="outline" size="sm" class="self-start" icon="plus" label="Add project" onPress={() => addProject()} /></If>
      <If when={empty() === "noneActiveInScope" || empty() === "noneInScope"}>
        <Button variant="outline" size="sm" class="self-start" label="Show all projects" onPress={() => scopeTo(null)} />
      </If>
      <If when={empty() === "noneOnServers"}><Button variant="outline" size="sm" class="self-start" label="Show all servers" onPress={() => setView({ hiddenServers: [] })} /></If>
    </View>
  );
}

/** Keeps the free height of a short list above its first shelf. */
function useShelfPush() {
  let viewport = 0;
  let content = 0;
  const measure = () => {
    const pushed = untracked(shelfPush);
    shelfPush.set(content === 0 ? 0 : Math.max(0, Math.floor(viewport - (content - pushed))));
  };
  return {
    onLayout: ({ bounds }: { bounds: Bounds }) => {
      viewport = bounds.size.height;
      measure();
    },
    onContentSizeChange: ({ size }: { size: { height: number } }) => {
      content = size.height;
      measure();
    },
  };
}

/** The usual height of a row in a list with folders; the other list has cards. */
const FOLDER_ROW = onPhone() ? 52 : 36;

function Threads(props: { onList: (list: ListRef | null) => void }) {
  let list: ListRef | null = null;
  const push = useShelfPush();
  useReveal(() => list);
  cleanup(() => props.onList(null));
  return (
    <View class="min-h-0 flex-1" {...listKeys(() => list)}>
      <List
        keyboardShouldPersistTaps="handled"
        ref={(made) => {
          list = made;
          props.onList(made);
        }}
        each={sidebarData().keys()}
        keyExtractor={(key) => key}
        estimatedItemSize={setting("sidebarProjectFolders") ? FOLDER_ROW : 78}
        class="min-h-0 flex-1"
        // The last row can go above a phone's round button.
        contentClass={onePage() ? "px-1 pb-24 pt-2" : "px-2 pb-2"}
        onLayout={push.onLayout}
        onContentSizeChange={push.onContentSizeChange}
        accessibilityLabel="Threads"
        empty={() => <Nothing />}
      >
        {(key) => <RowView id={key()} />}
      </List>
      <EmptyPlaces />
    </View>
  );
}

export const Sidebar = () => <ThreadList header={<Header />} />;

/** The threads, or what a search for them finds. A phone has a header of its own above it. */
export function ThreadList(props: { header?: JSX.Element }) {
  let list: ListRef | null = null;
  useOptions();
  useRowMotion();
  const inside = focusWithin();
  registerRegion("sidebar", () => (list ? focusRows(list) : focusSearch()), inside.focused);
  return (
    <View class="min-h-0 flex-1" {...inside.handlers} {...listTakesFiles()}>
      {props.header}
      <RecentSearches />
      <If when={query().trim() === ""} else={<SearchResults />}>
        <Threads onList={(made) => (list = made)} />
      </If>
      <FileDropHint />
      {onPhone() ? (
        <>
          <View class="flex-row px-3"><UndoNotice /></View>
          <SnoozeSheet />
        </>
      ) : null}
    </View>
  );
}
