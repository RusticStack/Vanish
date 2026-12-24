// The tab Subagents: every agent the chat started, newest first, with the agents of agents below them.
import { List, signal, Text, untracked, View } from "nsh";
import { chatKey, timeAgo, type ChatRef, type PanelProps } from "../../shell/api";
import { panel } from "../../shell/panels";
import { sideThreadPlace } from "../../shell/side-threads";
import { useClock } from "../../shell/time";
import { Button, cx, EmptyState, focusRing, Icon, phone, ProviderIcon, Spinner } from "../../ui";
import { openAgents, type Agents, type FamilyRow, type FamilyTone } from "./data";
import { Computer, Elapsed, openRow, RowExtras, stopLabel, stopRow, timed } from "./parts";

const MINUTE = 60_000;
const indent = (row: FamilyRow) => 8 + Math.min(row.depth, 3) * 20;
const dots: Record<FamilyTone, string> = { busy: "bg-info", failed: "bg-destructive", done: "bg-success", quiet: "bg-muted-foreground" };

function Picture(props: { row: FamilyRow }) {
  return (
    <View class="size-6 shrink-0 items-center justify-center rounded-full border border-border bg-muted">
      <If when={props.row.provider} else={<Icon name="bot" size="sm" />}>{(provider) => <ProviderIcon provider={provider()} size="sm" />}</If>
      <View class={cx("absolute -bottom-0.5 -right-0.5 size-2 rounded-full border-2 border-background", dots[props.row.tone])} />
    </View>
  );
}

/** How it is doing, for as long as that says more than the time. */
function State(props: { row: FamilyRow }) {
  const speaks = () => props.row.attention != null || props.row.tone === "busy" || props.row.tone === "failed" || !timed(props.row);
  const ink = () => (props.row.attention != null || props.row.tone === "busy" ? "text-info-foreground" : props.row.tone === "failed" ? "text-destructive-foreground" : "text-muted-foreground");
  return (
    <View class="shrink-0 flex-row items-center gap-1">
      <If when={speaks()}><Text class={cx("text-2xs", ink(), props.row.attention != null && "font-medium")}>{props.row.attention ?? props.row.status}</Text></If>
      <If when={speaks() && timed(props.row)}><Text class={cx("text-2xs", ink())}>·</Text></If>
      <Elapsed row={props.row} />
    </View>
  );
}

function Ago(props: { at: number }) {
  const now = useClock(MINUTE);
  return <Text class="shrink-0 text-2xs tabular-nums text-muted-foreground">{timeAgo(props.at, now())}</Text>;
}

/** What it runs with, its branch, and the last it did. */
function Facts(props: { row: FamilyRow }) {
  const before = () => props.row.model != null || props.row.branch != null;
  return (
    <View class="min-h-4 flex-row items-center gap-1.5">
      <If when={props.row.model}>{(model) => <Text class="shrink-0 text-2xs text-muted-foreground">{model()}</Text>}</If>
      <If when={props.row.branch}>
        {(branch) => (
          <View class="max-w-28 shrink flex-row items-center gap-0.5">
            <Icon name="git-branch" size="xs" />
            <Text class="min-w-0 truncate text-2xs text-muted-foreground">{branch()}</Text>
          </View>
        )}
      </If>
      <Text class={cx("min-w-0 flex-1 truncate text-2xs", props.row.tone === "failed" ? "text-destructive-foreground" : "text-muted-foreground")}>
        {props.row.detail == null ? "" : before() ? `· ${props.row.detail}` : props.row.detail}
      </Text>
      <If when={props.row.tone !== "busy" ? props.row.updated : null}>{(at) => <Ago at={at()} />}</If>
    </View>
  );
}

function Agent(props: { server: string; row: FamilyRow; agents: Agents }) {
  const stopping = signal(false);
  const stop = async () => {
    stopping.set(true);
    await stopRow(props.row, props.agents.stop);
    stopping.set(false);
  };
  const folds = () => props.row.open != null;
  const open = () => props.row.thread != null && panel().surfaces.some((surface) => surface.id === `thread:${chatKey({ server: props.row.server ?? props.server, thread: props.row.thread! })}`);
  const described = () => props.row.model != null || props.row.branch != null || props.row.detail != null || (props.row.tone !== "busy" && props.row.updated != null);
  return (
    <View class="flex-row items-center gap-0.5">
      <RowExtras
        server={props.server}
        row={props.row}
        stop={props.agents.stop}
        trigger={
          <View
            class={cx("group min-h-10 min-w-0 flex-1 flex-row items-center gap-2.5 rounded-md py-1.5 pr-1.5 hover:bg-accent", focusRing)}
            style={{ paddingLeft: indent(props.row) }}
            role="button"
            focusable
            accessible
            accessibilityLabel={props.row.title}
            accessibilityValue={{ text: props.row.attention ?? props.row.status }}
            onPress={(event) => (props.row.thread == null ? folds() && props.agents.toggle(props.row.key, !props.row.open) : openRow(props.server, props.row, sideThreadPlace(event.modifiers.control)))}
          >
            <Picture row={props.row} />
            <View class="min-w-0 flex-1">
              <View class="min-h-5 flex-row items-center gap-1.5">
                <Text class="min-w-0 shrink truncate text-sm font-medium text-foreground">{props.row.title}</Text>
                <Computer row={props.row} />
                <If when={open()}><View class="size-1.5 shrink-0 rounded-full bg-primary" accessible accessibilityLabel="Open in a tab" /></If>
                <If when={props.row.children > 0}>
                  <View class="shrink-0 flex-row items-center gap-0.5" accessible accessibilityLabel={`${props.row.children} agents of its own`}>
                    <Icon name="git-fork" size="xs" />
                    <Text class="text-2xs tabular-nums text-muted-foreground">{String(props.row.children)}</Text>
                  </View>
                </If>
                <View class="flex-1" />
                <View class={cx("shrink-0", props.row.thread != null && "group-hover:hidden")}><State row={props.row} /></View>
                <If when={props.row.thread != null}>
                  <View class="hidden shrink-0 flex-row items-center gap-0.5 group-hover:flex">
                    <If when={props.row.stops != null}>
                      <Button size="icon-micro" variant="ghost-muted" icon="square" loading={stopping()} hint={stopLabel(props.row)} accessibilityLabel={`${stopLabel(props.row)} ${props.row.title}`} onPress={() => void stop()} />
                    </If>
                    <Button size="icon-micro" variant="ghost-muted" icon="arrow-up-right" hint="Open in main view" onPress={() => openRow(props.server, props.row, "main")} />
                  </View>
                </If>
              </View>
              <If when={described()}><Facts row={props.row} /></If>
            </View>
          </View>
        }
      />
      <If when={folds()}>
        <Button
          size="icon-micro"
          variant="ghost-muted"
          icon={props.row.open ? "chevron-up" : "chevron-down"}
          accessibilityLabel={`${props.row.open ? "Collapse" : "Expand"} ${props.row.title}`}
          onPress={() => props.agents.toggle(props.row.key, !props.row.open)}
        />
      </If>
    </View>
  );
}

function Phase(props: { row: FamilyRow; agents: Agents }) {
  return (
    <View
      class={cx("min-h-7 flex-row items-center gap-1.5 rounded-md pr-2 hover:bg-accent", phone("min-h-12"), focusRing)}
      style={{ paddingLeft: indent(props.row) }}
      role="button"
      focusable
      accessible
      accessibilityLabel={props.row.title}
      accessibilityValue={{ text: `${props.row.settled} of ${props.row.members} agents` }}
      accessibilityState={{ expanded: props.row.open === true }}
      onPress={() => props.agents.toggle(props.row.key, !props.row.open)}
    >
      <Icon name={props.row.open ? "chevron-down" : "chevron-right"} size="xs" />
      <Text class="min-w-0 flex-1 truncate text-xs font-medium text-muted-foreground">{props.row.title}</Text>
      <Text class="text-2xs tabular-nums text-muted-foreground">{`${props.row.settled}/${props.row.members}`}</Text>
      <Elapsed row={props.row} />
    </View>
  );
}

function Nothing(props: { agents: Agents }) {
  const failed = () => props.agents.failed();
  return (
    <If when={failed() || !props.agents.summary().incomplete} else={
      <View class="flex-1 items-center justify-center gap-2 p-6">
        <Spinner size="sm" tone="muted" label="Loading subagents" />
        <Text class="text-xs text-muted-foreground">Loading…</Text>
      </View>
    }>
      <EmptyState
        icon="bot"
        title={failed() ? "Could not load subagents" : "No subagents yet"}
        description={failed() ? undefined : "Agents that work for this thread show up here."}
        actions={<If when={failed()}><Button size="sm" variant="outline" icon="rotate-ccw" label="Try again" onPress={() => props.agents.retry()} /></If>}
      />
    </If>
  );
}

function Tab(props: { chat: ChatRef }) {
  const chat = untracked(() => props.chat);
  const agents = openAgents(chat);
  return (
    <View class="min-h-0 flex-1">
      <If when={agents.rows.keys().length > 0} else={<Nothing agents={agents} />}>
        <List each={agents.rows.keys()} keyExtractor={(key) => key} estimatedItemSize={48} class="min-h-0 flex-1" contentClass="p-1.5" accessibilityLabel="Subagents">
          {(key) => (
            <If when={agents.rows.row(key())}>
              {(row) => (
                <If when={row().kind === "phase"} else={<Agent server={chat.server} row={row()} agents={agents} />}>
                  <Phase row={row()} agents={agents} />
                </If>
              )}
            </If>
          )}
        </List>
        <If when={agents.failed()}>
          <View class="flex-row items-center gap-2 border-t border-border px-3 py-1.5">
            <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">Could not load all subagents</Text>
            <Button size="xs" variant="outline" label="Try again" onPress={() => agents.retry()} />
          </View>
        </If>
        <View class="border-t border-border px-3 py-1.5">
          <Text class="truncate text-2xs tabular-nums text-muted-foreground">{`${agents.summary().text} · ${agents.summary().total} ${agents.summary().total === 1 ? "subagent" : "subagents"}`}</Text>
        </View>
      </If>
    </View>
  );
}

export function SubagentsPanel(props: PanelProps) {
  return (
    <If when={props.chat} else={<EmptyState icon="bot" title="No subagents yet" description="Agents that work for this thread show up here." />}>
      {(chat) => <Each of={[chat()]} key={chatKey}>{(shown) => <Tab chat={shown()} />}</Each>}
    </If>
  );
}
