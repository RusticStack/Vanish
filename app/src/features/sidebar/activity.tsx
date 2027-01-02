// Counts refer to chats. A waiting chat may have more than one request.
import { Text, View } from "nsh";
import { Button, cx, Icon, phone } from "../../ui";
import { addProject } from "./add-project";
import { sidebarData, type Activity } from "./data";
import { setQuery } from "./search";
import { browse, compactList, showList } from "./state";

const kinds = ["waiting", "running", "failed", "unread"] as const;
const cues = {
  waiting: { icon: "circle-help-filled", tone: "warning", title: "Waiting for you" },
  running: { icon: "circle-dashed", tone: "info", title: "Running chats" },
  failed: { icon: "circle-alert-filled", tone: "destructive", title: "Failed chats" },
  unread: { icon: "mail", tone: "success", title: "Unread results" },
} as const;

export const activityWords = (counts: Activity) => kinds.filter((key) => counts[key]).map((key) => `${counts[key]} ${key}`).join(", ");
const totals = () => sidebarData().summary().activity;

/** One target per filter, including its label. No per-row activity clocks. */
export function ActivityBar() {
  return (
    <View class={cx("flex-row items-center gap-0.5 border-b border-sidebar-border px-2 pb-1", phone("px-1 pb-0"))} role="group" accessibilityLabel="Chat activity">
      <Each of={kinds} key={(key) => key}>
        {(key) => (
          <Button
            variant="ghost"
            size="compact"
            class={cx("min-h-10 min-w-0 flex-1 px-0", phone("min-h-12"))}
            accessibilityLabel={cues[key()].title}
            accessibilityValue={{ text: String(totals()[key()]) }}
            hint={`${cues[key()].title} · ${totals()[key()]}`}
            selected={browse() === key()}
            onPress={() => showList(key())}
          >
            <View class="items-center">
              <View class="flex-row items-center gap-1">
                <Icon name={cues[key()].icon} size="xs" tone={totals()[key()] ? cues[key()].tone : "sidebar-muted"} />
                <Text class="text-xs font-medium tabular-nums text-sidebar-foreground">{totals()[key()]}</Text>
              </View>
              <Text class="text-xs text-sidebar-muted-foreground">{key()}</Text>
            </View>
          </Button>
        )}
      </Each>
    </View>
  );
}

/** Compact totals alongside the expansion control. The whole row opens the rest. */
export function HiddenActivity(props: { counts: Activity }) {
  return (
    <View class="shrink-0 flex-row items-center gap-2">
      <Each of={kinds.filter((key) => key !== "unread" && props.counts[key] > 0)} key={(key) => key}>
        {(key) => (
          <View class="flex-row items-center gap-0.5">
            <Icon name={cues[key()].icon} size="xs" tone={cues[key()].tone} />
            <Text class="text-xs tabular-nums text-sidebar-foreground">{props.counts[key()]}</Text>
          </View>
        )}
      </Each>
    </View>
  );
}

export function BrowseBar() {
  return (
    <View class={cx("flex-row items-center gap-1 border-t border-sidebar-border px-2 py-1", phone("min-h-12 py-0"))}>
      <Each of={["projects", "history"] as const} key={(key) => key}>
        {(key) => {
          const label = () => key() === "projects" ? "Projects" : "History";
          const count = () => key() === "projects" ? sidebarData().projects().length : totals().total;
          return (
            <Button
              variant="ghost" size="compact" class={cx("min-h-8 min-w-0 flex-1 px-0", phone("min-h-12"))}
              selected={browse() === key()} accessibilityLabel={label()} hint={`${label()} · ${count()}`} hintSide="top"
              accessibilityValue={{ text: String(count()) }}
              onPress={() => { setQuery(""); showList(key()); }}
            >
              <If when={!compactList()}><Icon name={key() === "projects" ? "folder" : "clock"} size="sm" tone="sidebar-muted" /></If>
              <Text class="truncate text-xs font-medium text-sidebar-foreground">{`${label()} · ${count()}`}</Text>
            </Button>
          );
        }}
      </Each>
    </View>
  );
}

export function ListTitle() {
  const title = () => {
    const key = browse();
    if (key === "projects") return "All projects";
    if (key === "history") return "Chat history";
    return key ? cues[key].title : "";
  };
  return (
    <View class={cx("min-h-8 flex-row items-center gap-1.5 pl-3 pr-1", phone("min-h-12 pl-4"))}>
      <Text role="header" class="min-w-0 flex-1 truncate text-sm font-medium text-sidebar-foreground">{title()}</Text>
      <If when={browse() === "projects"}>
        <Button variant="ghost-muted" size="icon-sm" icon="folder-plus" hint="Add project" onPress={() => addProject()} />
      </If>
      <Button variant="ghost-muted" size="icon-sm" icon="x" accessibilityLabel="Back to chat list" hint="Back to chat list" onPress={() => showList(null)} />
    </View>
  );
}
