// What is new about the programs of the agents, above the sidebar's last row: an update that runs or
// ended, one that is due, and a version too old to work.
import { cleanup, computed, effect, signal, Storage, Text, untracked, View, type Accessor } from "nsh";
import { AgentProgramNews, Live, type AgentNews, type AgentNewsKind } from "vanish-native";
import { liveValue, navigate, route } from "../../shell/api";
import { Button, cx, focusRing, Icon, providerLabels, Spinner, tooltip } from "../../ui";

const KEY = "vanish.read-agent-news";
/** So many are remembered as read. */
const KEPT = 60;
/** That an update is done needs no answer. */
const DONE_FOR = 3_000;

// Made here and not at the first use, see `data.ts`.
let source: Accessor<readonly AgentNews[]> = Live.fixtures() ? () => [] : liveValue(AgentProgramNews);
/** For pictures and tests. */
export const provideAgentNews = (other: Accessor<readonly AgentNews[]>) => void (source = other);

/** Null until this device has said what was read. */
const read = signal<readonly string[] | null>(null);
void Storage.getItem(KEY)
  .then((text) => {
    const keys: unknown = text ? JSON.parse(text) : [];
    read.set(Array.isArray(keys) ? keys.filter((key) => typeof key === "string") : []);
  })
  .catch((error) => {
    read.set([]);
    console.warn("the news that was read could not be read", error);
  });

/** All news of the kind that matters most. */
const shown = computed((): readonly AgentNews[] => {
  const known = read();
  if (known === null) return [];
  const fresh = source().filter((news) => !known.includes(news.key));
  return fresh.filter((news) => news.kind === fresh[0]!.kind);
});

function markRead(news: readonly AgentNews[]) {
  // Who put away that an update failed does not want to hear next that it is available.
  const about = new Set(news.map((item) => item.about));
  const keys = untracked(source).filter((item) => about.has(item.about)).map((item) => item.key);
  const next = [...new Set([...(untracked(read) ?? []), ...keys])].slice(-KEPT);
  read.set(next);
  void Storage.setItem(KEY, JSON.stringify(next)).catch((error) => console.warn("the news that was read could not be saved", error));
}

function title(news: readonly AgentNews[]) {
  const [first] = news;
  if (!first) return "";
  if (news.length > 1) {
    const count = `${news.length} agents`;
    switch (first.kind) {
      case "updating": return `Updating ${count}`;
      case "failed": return `${count} could not be updated`;
      case "unchanged": return `${count} still need an update`;
      case "updated": return `${count} updated`;
      case "required": return `${count} need an update to work`;
      case "available": return `Updates for ${count}`;
    }
  }
  const name = providerLabels[first.provider];
  const place = first.serverLabel ? ` on ${first.serverLabel}` : "";
  switch (first.kind) {
    case "updating": return `Updating ${name}${place}`;
    case "failed": return `${name} could not be updated${place}`;
    case "unchanged": return `${name} still needs an update${place}`;
    case "updated": return `${name} updated${place}`;
    case "required": return `${name} needs an update to work${place}`;
    case "available": return `${name} ${first.version ?? "update"} is available${place}`;
  }
}

const looks: Record<AgentNewsKind, string> = {
  updating: "bg-sidebar-hover",
  updated: "bg-sidebar-hover",
  available: "bg-sidebar-hover",
  failed: "bg-destructive/10",
  unchanged: "bg-warning/10",
  required: "bg-warning/10",
};
const inks: Partial<Record<AgentNewsKind, string>> = { failed: "text-destructive-foreground", unchanged: "text-warning-foreground", required: "text-warning-foreground" };

function Mark(props: { kind: AgentNewsKind }) {
  return (
    <If when={props.kind === "updating"} else={
      <Icon
        name={props.kind === "updated" ? "circle-check" : props.kind === "available" ? "download" : "triangle-alert"}
        size="sm"
        tone={props.kind === "failed" ? "destructive" : props.kind === "updated" || props.kind === "available" ? "sidebar-muted" : "warning"}
      />
    }>
      <Spinner size="xs" tone="sidebar-muted" />
    </If>
  );
}

export function AgentNewsNotice() {
  effect(() => {
    const news = shown();
    if (news[0]?.kind !== "updated") return;
    const timer = setTimeout(() => markRead(news), DONE_FOR);
    cleanup(() => clearTimeout(timer));
  });
  const page = () => route().name === "settings" && (route() as { page?: string }).page === "providers";
  const first = () => (page() ? undefined : shown()[0]);
  return (
    <If when={first()}>
      {(news) => (
        <View class={cx("mx-2 min-h-7 flex-row items-center rounded-md pr-1", looks[news().kind])}>
          <View
            class={cx("min-h-7 min-w-0 flex-1 flex-row items-center gap-2 rounded-md px-2 hover:opacity-80", focusRing)}
            role="button"
            focusable
            accessible
            accessibilityLabel={title(shown())}
            accessibilityLiveRegion="polite"
            tooltip={news().message ? tooltip(news().message!, undefined, "top") : undefined}
            onPress={() => navigate({ name: "settings", page: "providers" })}
          >
            <Mark kind={news().kind} />
            <Text class={cx("min-w-0 flex-1 truncate text-xs", inks[news().kind] ?? "text-sidebar-foreground")}>{title(shown())}</Text>
          </View>
          <If when={news().kind !== "updating"}>
            <Button size="icon-micro" variant="ghost-muted" icon="x" accessibilityLabel="Dismiss" onPress={() => markRead(untracked(shown))} />
          </If>
        </View>
      )}
    </If>
  );
}
