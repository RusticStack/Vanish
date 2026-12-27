// What the rows about other chats share: the mark with its dot, how long an agent has worked, the
// card beside a row, and where a press leads.
import { Text, View, type JSX } from "nsh";
import { attempt, type ChatRef } from "../../shell/api";
import { openSideThread, type Place } from "../../shell/side-threads";
import { useClock } from "../../shell/time";
import { ContextMenu, cx, HoverCard, Icon, ProviderIcon, type IconName, type MenuEntry } from "../../ui";
import type { FamilyKind, FamilyRow, FamilyTone } from "./data";

const icons: Record<FamilyKind, IconName> = {
  parent: "corner-left-up",
  parentAgent: "corner-left-up",
  fork: "git-fork",
  transfer: "git-fork",
  sideChat: "messages-square",
  agent: "bot",
  started: "message-square",
  workflow: "bot",
  phase: "bot",
  member: "bot",
};
const dots: Record<FamilyTone, string> = { busy: "bg-info", failed: "bg-destructive", done: "bg-success", quiet: "bg-muted-foreground" };
export const isAgent = (row: FamilyRow) => row.kind === "agent" || row.kind === "workflow" || row.kind === "member";
/** These open like any other chat, never beside this one. */
const opensHere = (row: FamilyRow) => row.kind === "parent" || row.kind === "parentAgent" || row.kind === "fork" || row.kind === "transfer";

/** Whose agent it is or how the chat belongs here, with a dot for how it is doing. */
export function Mark(props: { row: FamilyRow; class: string }) {
  return (
    <View class="size-4 shrink-0 items-center justify-center">
      <If when={isAgent(props.row) ? props.row.provider : null} else={<Icon name={icons[props.row.kind]} size="sm" />}>
        {(provider) => <ProviderIcon provider={provider()} size="sm" />}
      </If>
      <View class={cx("absolute -bottom-1 left-2.5 size-2 rounded-full border-2", props.class, dots[props.row.tone])} />
    </View>
  );
}

/** "12s", "4m", "1h 05m"; in full "4m 09s". */
function lasted(ms: number, full: boolean) {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  const minutes = Math.floor(seconds / 60);
  const two = (part: number) => String(part).padStart(2, "0");
  if (minutes === 0) return `${seconds}s`;
  if (minutes < 60) return full ? `${minutes}m ${two(seconds % 60)}s` : `${minutes}m`;
  return !full && minutes >= 600 ? `${Math.floor(minutes / 60)}h` : `${Math.floor(minutes / 60)}h ${two(minutes % 60)}m`;
}

function Ticking(props: { since: number; full: boolean; class: string }) {
  const now = useClock(1000);
  return <Text class={props.class}>{lasted(now() - props.since, props.full)}</Text>;
}

/** How long an agent has worked. The clock runs only while it does. */
export function Elapsed(props: { row: FamilyRow; full?: boolean; class?: string }) {
  const look = () => cx("text-2xs tabular-nums text-muted-foreground", props.class);
  return (
    <If when={!props.row.cached} else={<Text class={look()}>From an earlier run</Text>}>
      <If when={props.row.started != null}>
        <If when={props.row.ended == null} else={<Text class={look()}>{lasted((props.row.ended ?? 0) - (props.row.started ?? 0), props.full === true)}</Text>}>
          <Ticking since={props.row.started ?? 0} full={props.full === true} class={look()} />
        </If>
      </If>
    </If>
  );
}

export const timed = (row: FamilyRow) => row.cached || row.started != null;

export const inks: Record<FamilyTone, string> = { busy: "text-info-foreground", failed: "text-destructive-foreground", done: "text-success-foreground", quiet: "text-muted-foreground" };
const marks: Record<FamilyTone, IconName> = { busy: "circle-dashed", failed: "circle-x", done: "check", quiet: "circle-dashed" };
const tints = { busy: "info", failed: "destructive", done: "success", quiet: "muted" } as const;

const placeIcons: Record<string, IconName> = { Branch: "git-branch", Computer: "server" };

/** The other computer an agent works on. */
export function Computer(props: { row: FamilyRow }) {
  return (
    <If when={props.row.computer}>
      {(name) => <Text class="max-w-24 shrink truncate text-2xs text-muted-foreground">{`on ${name()}`}</Text>}
    </If>
  );
}

function Fact(props: { icon: IconName; label?: string; text: string }) {
  return (
    <View class="flex-row items-center gap-2" accessible accessibilityLabel={[props.label, props.text].filter(Boolean).join(": ")}>
      <Icon name={props.icon} size="sm" />
      <Text class="line-clamp-3 min-w-0 flex-1 text-xs text-muted-foreground">{props.text}</Text>
    </View>
  );
}

/** What an agent runs with, how it is doing and what it did last. */
export function AgentCard(props: { row: FamilyRow }) {
  const runs = () => [props.row.model, props.row.effort].filter(Boolean).join(" · ");
  return (
    <View class="w-72 gap-2">
      <Text class="text-sm font-medium text-foreground">{props.row.title}</Text>
      <If when={runs()}>
        <View class="flex-row items-center gap-2">
          <If when={props.row.provider} else={<Icon name="bot" size="sm" />}>{(provider) => <ProviderIcon provider={provider()} size="sm" />}</If>
          <Text class="min-w-0 flex-1 truncate text-xs text-foreground">{runs()}</Text>
        </View>
      </If>
      <If when={props.row.role}>{(role) => <Fact icon="bot" label="Kind" text={role()} />}</If>
      <View class="flex-row items-center gap-2">
        <Icon name={marks[props.row.tone]} size="sm" tone={tints[props.row.tone]} />
        <Text class={cx("flex-1 text-xs font-medium", inks[props.row.tone])}>{props.row.attention ?? props.row.status}</Text>
        <Elapsed row={props.row} full class="text-xs" />
      </View>
      <Each of={props.row.places} key={(place) => place.label}>
        {(place) => <Fact icon={placeIcons[place().label] ?? "folder"} label={place().label} text={place().value} />}
      </Each>
      <If when={props.row.detail}>{(detail) => <Fact icon="square-terminal" text={detail()} />}</If>
      <If when={props.row.usage}>{(usage) => <Fact icon="wrench" label="Used" text={usage()} />}</If>
    </View>
  );
}

/** What a press on a chat that is no agent does. */
const hints: Partial<Record<FamilyKind, string>> = {
  parent: "Opens the thread this one was forked from",
  parentAgent: "Opens the thread whose agent started this one",
  fork: "Opens the fork",
  transfer: "Opens the thread its context went to or came from",
  sideChat: "Opens the side chat",
};

export function openRow(server: string, row: FamilyRow, place: Place) {
  if (row.thread == null) return;
  const chat: ChatRef = { server: row.server ?? server, thread: row.thread };
  openSideThread(chat, row.title, opensHere(row) ? "main" : place);
}

const stopped = (row: FamilyRow) => (row.stops === "workflow" ? "workflow" : row.kind === "started" ? "thread" : "subagent");
export const stopLabel = (row: FamilyRow) => (row.stops === "workflow" ? "Stop entire workflow" : `Stop ${stopped(row)}`);
export const stopRow = (row: FamilyRow, stop: (key: string) => Promise<void>) => attempt(`Could not stop the ${stopped(row)}`, stop(row.key));

/** A row's menu and the card beside it; it takes the room left on its line. */
export function RowExtras(props: { server: string; row: FamilyRow; stop: (key: string) => Promise<void>; trigger: JSX.Element; card?: "left" | "top" }) {
  const items = (): MenuEntry[] => [
    props.row.thread != null && !opensHere(props.row) && { label: "Open in side panel", icon: "panel-right", onSelect: () => openRow(props.server, props.row, "panel") },
    props.row.thread != null && { label: "Open in main view", icon: "arrow-up-right", onSelect: () => openRow(props.server, props.row, "main") },
    props.row.stops != null && "separator",
    props.row.stops != null && { label: stopLabel(props.row), icon: "square", destructive: true, onSelect: () => void stopRow(props.row, props.stop) },
  ];
  return (
    <ContextMenu
      class="min-w-0 flex-1"
      items={items()}
      trigger={
        <HoverCard placement={props.card ?? "left"} trigger={props.trigger}>
          <If when={isAgent(props.row) || props.row.kind === "started"} else={
            <View class="w-60 gap-1">
              <Text class="text-sm font-medium text-foreground">{props.row.title}</Text>
              <Text class="text-xs text-muted-foreground">{hints[props.row.kind] ?? ""}</Text>
            </View>
          }>
            <AgentCard row={props.row} />
          </If>
        </HoverCard>
      }
    />
  );
}
