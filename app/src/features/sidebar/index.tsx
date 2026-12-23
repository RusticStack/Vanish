// The list of projects and threads.
import { List, Text, View, type ListRef } from "nsh";
import { registerRegion } from "../../shell/api";
import { Button, Skeleton } from "../../ui";
import { lastUndo, undo } from "./actions";
import { addProject } from "./add-project";
import { sidebarData } from "./data";
import { focusSearch, Header } from "./header";
import { useSidebarCommands } from "./keys";
import { RowView } from "./rows";
import { query, SearchResults } from "./search";
import { SnoozeDialog } from "./snooze-dialog";
import { scoped, scopeTo, setView, useOptions } from "./state";

/** Why the list is empty, and the way out. */
function Nothing() {
  const empty = () => sidebarData().summary().empty;
  const names = () => (scoped().length === 1 ? scoped()[0]!.title : "these projects");
  return (
    <View class="gap-2 px-2.5 py-3">
      {empty() === "loading" ? (
        <View class="gap-3" accessible accessibilityLabel="Loading threads">
          <Skeleton class="h-14 w-full" />
          <Skeleton class="h-14 w-full" />
          <Skeleton class="h-14 w-full" />
        </View>
      ) : (
        <Text class="text-xs text-sidebar-muted-foreground">
          {empty() === "noProjects"
            ? "No projects yet"
            : empty() === "noneActiveInScope"
              ? `No active threads in ${names()}`
              : empty() === "noneInScope"
                ? `No threads in ${names()} yet`
                : empty() === "noneOnServers"
                  ? "No threads on the selected servers"
                  : "No threads yet"}
        </Text>
      )}
      {empty() === "noProjects" ? <Button variant="outline" size="sm" class="self-start" icon="plus" label="Add project" onPress={() => addProject()} /> : null}
      {empty() === "noneActiveInScope" || empty() === "noneInScope" ? (
        <Button variant="outline" size="sm" class="self-start" label="Show all projects" onPress={() => scopeTo(null)} />
      ) : null}
      {empty() === "noneOnServers" ? <Button variant="outline" size="sm" class="self-start" label="Show all servers" onPress={() => setView({ hiddenServers: [] })} /> : null}
    </View>
  );
}

function Older() {
  const older = () => sidebarData().summary().older;
  return (
    <>
      {older() === "loading" ? <Text class="px-4 py-2 text-xs text-sidebar-muted-foreground">Loading</Text> : null}
      {older() === "failed" ? (
        <View class="flex-row items-center gap-2 px-4 py-2">
          <Text class="min-w-0 flex-1 text-xs text-sidebar-muted-foreground">Could not load older threads.</Text>
          <Button variant="ghost" size="xs" label="Retry" onPress={() => sidebarData().loadOlder()} />
        </View>
      ) : null}
    </>
  );
}

/** The way back from the last settle, snooze, unpin or archive. */
function UndoNotice() {
  return (
    <If when={lastUndo()}>
      {(last) => (
        <View class="min-h-7 flex-row items-center gap-1 px-4" accessible accessibilityLiveRegion="polite">
          <Text class="text-xs text-sidebar-muted-foreground">{`${last().words},`}</Text>
          <Button variant="link" size="xs" label="undo" onPress={undo} />
        </View>
      )}
    </If>
  );
}

export function Sidebar() {
  let list: ListRef | null = null;
  useOptions();
  useSidebarCommands();
  registerRegion("sidebar", () => (list ? list.focus() : focusSearch()));
  return (
    <View class="min-h-0 flex-1">
      <Header />
      <If when={query().trim() === ""} else={<SearchResults />}>
        <List
          ref={(ref) => (list = ref)}
          each={sidebarData().keys()}
          keyExtractor={(key) => key}
          estimatedItemSize={78}
          class="min-h-0 flex-1"
          contentClass="px-2 pb-2"
          accessibilityLabel="Threads"
          empty={() => <Nothing />}
          footer={() => <Older />}
          onLoadMore={() => sidebarData().loadOlder()}
        >
          {(key) => <RowView id={key()} />}
        </List>
      </If>
      <UndoNotice />
      <SnoozeDialog />
    </View>
  );
}
