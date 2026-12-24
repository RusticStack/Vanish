// The sections Lineage and Side chats of the thread panel.
import { Scroll, signal, Text, untracked, View } from "nsh";
import { attempt, chatKey, navigate, type ChatRef } from "../../shell/api";
import { openSurface, panel, setPanelOpen } from "../../shell/panels";
import { sideThreadPlace } from "../../shell/side-threads";
import { Button, cx, focusRing, Icon, Menu, onPhone, phone, Spinner } from "../../ui";
import { openFamily, type ChatFamily, type Family, type FamilyRow } from "./data";
import { Computer, Elapsed, isAgent, Mark, openRow, RowExtras, stopLabel, stopRow, timed } from "./parts";

const FIRST = 6;
const PAGE = 12;
const line = cx("flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", onPhone() ? "min-h-12" : "min-h-8");

/** Gives what a fork found out to the chat it came from, and goes there. */
function MergeBack(props: { server: string; family: Family; merge: NonNullable<ChatFamily["merge"]> }) {
  const busy = signal(false);
  const merge = async () => {
    const chat = { server: props.server, thread: props.merge.thread };
    busy.set(true);
    if (await attempt("Could not merge back", props.family.mergeBack())) navigate({ name: "chat", chat });
    busy.set(false);
  };
  return (
    <Button
      size="icon-xs"
      variant="ghost-muted"
      icon="git-merge"
      loading={busy()}
      disabled={!props.merge.ready || busy()}
      hint={props.merge.ready ? `Merge this conversation back into ${props.merge.title ?? "its source"}` : "Complete a run in this fork before merging it back"}
      onPress={() => void merge()}
    />
  );
}

/** One chat or agent, on one line. */
function Relative(props: { server: string; row: FamilyRow; family: Family; merge: ChatFamily["merge"] }) {
  const stopping = signal(false);
  const merges = () => (props.merge && props.merge.thread === props.row.thread && !isAgent(props.row) ? props.merge : null);
  const stop = async () => {
    stopping.set(true);
    await stopRow(props.row, props.family.stop);
    stopping.set(false);
  };
  const failed = () => props.row.tone === "failed";
  const folds = () => props.row.open != null;
  return (
    <View class="flex-row items-center gap-0.5" style={{ paddingLeft: props.row.depth * 16 }}>
      <RowExtras
        server={props.server}
        row={props.row}
        stop={props.family.stop}
        trigger={
          <View
            class={cx(line, "group min-w-0 flex-1", focusRing)}
            role="button"
            focusable
            accessible
            accessibilityLabel={props.row.title}
            accessibilityValue={{ text: props.row.attention ?? props.row.status }}
            onPress={(event) => (props.row.thread == null ? folds() && props.family.toggle(props.row.key, !props.row.open) : openRow(props.server, props.row, sideThreadPlace(event.modifiers.control)))}
          >
            <Mark row={props.row} class="border-card" />
            <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{props.row.title}</Text>
            <Computer row={props.row} />
            <View class={cx("shrink-0 flex-row items-center", props.row.stops != null && "group-hover:hidden")}>
              <If when={!failed() && props.row.attention == null && timed(props.row)} else={
                <Text class={cx("text-2xs", props.row.attention != null ? "font-medium text-info-foreground" : failed() ? "text-destructive-foreground" : "text-muted-foreground")}>{props.row.attention ?? props.row.status}</Text>
              }>
                <Elapsed row={props.row} />
              </If>
            </View>
            <If when={props.row.stops != null}>
              <View class="hidden shrink-0 flex-row items-center group-hover:flex">
                <Button size="icon-micro" variant="ghost-muted" icon="square" loading={stopping()} hint={stopLabel(props.row)} accessibilityLabel={`${stopLabel(props.row)} ${props.row.title}`} onPress={() => void stop()} />
              </View>
            </If>
          </View>
        }
      />
      <If when={merges()}>{(merge) => <MergeBack server={props.server} family={props.family} merge={merge()} />}</If>
      <If when={folds()}>
        <Button
          size="icon-xs"
          variant="ghost-muted"
          icon={props.row.open ? "chevron-up" : "chevron-down"}
          accessibilityLabel={`${props.row.open ? "Collapse" : "Expand"} ${props.row.title}`}
          onPress={() => props.family.toggle(props.row.key, !props.row.open)}
        />
      </If>
    </View>
  );
}

/** A step of a workflow: how many of its agents are done. */
function Phase(props: { row: FamilyRow; family: Family }) {
  return (
    <View
      class={cx("min-h-7 flex-row items-center gap-1.5 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
      style={{ marginLeft: props.row.depth * 16 }}
      role="button"
      focusable
      accessible
      accessibilityLabel={props.row.title}
      accessibilityValue={{ text: `${props.row.settled} of ${props.row.members} agents` }}
      accessibilityState={{ expanded: props.row.open === true }}
      onPress={() => props.family.toggle(props.row.key, !props.row.open)}
    >
      <Icon name={props.row.open ? "chevron-down" : "chevron-right"} size="xs" />
      <Text class={cx("min-w-0 flex-1 truncate text-xs font-medium", props.row.tone === "busy" ? "text-foreground" : "text-muted-foreground")}>{props.row.title}</Text>
      <If when={props.row.tone === "failed"}><Text class="text-2xs text-destructive-foreground">Failed</Text></If>
      <Text class="text-2xs tabular-nums text-muted-foreground">{`${props.row.settled}/${props.row.members}`}</Text>
      <Elapsed row={props.row} />
    </View>
  );
}

function Rows(props: { server: string; rows: readonly FamilyRow[]; family: Family; label: string }) {
  const shown = signal(FIRST);
  const hidden = () => Math.max(0, props.rows.length - shown());
  return (
    <If when={props.rows.length > 0}>
      <Scroll class="max-h-54" accessibilityLabel={props.label}>
        <Each of={props.rows.slice(0, shown())} key={(row) => row.key}>
          {(row) => (
            <If when={row().kind === "phase"} else={<Relative server={props.server} row={row()} family={props.family} merge={props.family.state().merge} />}>
              <Phase row={row()} family={props.family} />
            </If>
          )}
        </Each>
      </Scroll>
      <If when={hidden() > 0}>
        <Button class="self-stretch justify-start" size="sm" variant="ghost-muted" icon="plus" label={`Show ${Math.min(hidden(), PAGE)} more`} onPress={() => shown.update((count) => count + PAGE)} />
      </If>
    </If>
  );
}

/** Agents that are done, folded into one line. */
function Previous(props: { server: string; rows: readonly FamilyRow[]; family: Family }) {
  const open = signal(false);
  const failed = () => props.rows.filter((row) => row.tone === "failed").length;
  const toggle = () => {
    open.update((is) => !is);
    // The rest about them is read once somebody looks.
    props.family.toggle("previous", untracked(open));
  };
  return (
    <If when={props.rows.length > 0}>
      <View class={cx(line, focusRing)} role="button" focusable accessible accessibilityLabel="Previous agents" accessibilityValue={{ text: String(props.rows.length) }} accessibilityState={{ expanded: open() }} onPress={toggle}>
        <Icon name="bot" size="sm" />
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">Previous agents</Text>
        <If when={failed() > 0}><Text class="text-2xs text-destructive-foreground">{`${failed()} failed`}</Text></If>
        <If when={!open()}><Text class="text-xs tabular-nums text-muted-foreground">{String(props.rows.length)}</Text></If>
        <Icon name={open() ? "chevron-down" : "chevron-right"} size="xs" />
      </View>
      <If when={open()}><Rows server={props.server} rows={props.rows} family={props.family} label="Previous agents" /></If>
    </If>
  );
}

const Rule = () => <View class="-mx-2 my-1 h-px bg-border" />;
const agentsShown = () => panel().open && panel().active === "subagents";

function Heading(props: { family: Family }) {
  const state = props.family.state;
  return (
    <View class="min-h-7 flex-row items-center gap-0.5 pl-2">
      <Text class="min-w-0 flex-1 truncate text-xs font-medium text-muted-foreground" role="header">{state().running > 0 ? `Lineage · ${state().running} running` : "Lineage"}</Text>
      <If when={state().hasAgents || agentsShown()}>
        <Button
          size="icon-xs"
          variant="ghost-muted"
          icon="panel-right"
          hint={agentsShown() ? "Close right panel" : "Open subagents in panel"}
          onPress={() => (agentsShown() ? setPanelOpen(false) : openSurface("subagents"))}
        />
      </If>
      <If when={state().canDisconnect}>
        <Menu
          align="end"
          trigger={<Button size="icon-xs" variant="ghost-muted" icon="ellipsis" accessibilityLabel="More thread actions" />}
          items={[{ label: "Disconnect agent session", icon: "unplug", onSelect: () => void attempt("Could not disconnect the agent session", props.family.disconnect()) }]}
        />
      </If>
    </View>
  );
}

function Sections(props: { chat: ChatRef; lineage: boolean; sideChats: boolean }) {
  const server = untracked(() => props.chat.server);
  const family = openFamily(untracked(() => props.chat));
  const state = family.state;
  const shown = () => {
    const { chats, active, previous, running, hasAgents, canDisconnect, sideChats } = state();
    return chats.length + active.length + previous.length + running > 0 || hasAgents || (canDisconnect && sideChats.length > 0);
  };
  // Earlier agents alone name themselves.
  const headed = () => state().hasAgents || state().canDisconnect || state().running > 0 || state().chats.length + state().active.length > 0;
  return (
    <>
      <If when={props.lineage && shown()}>
        <If when={headed()}><Heading family={family} /></If>
        <Rows server={server} rows={state().chats} family={family} label="Related threads" />
        <Rows server={server} rows={state().active} family={family} label="Agents" />
        <Previous server={server} rows={state().previous} family={family} />
      </If>
      <If when={props.sideChats && state().sideChats.length > 0}>
        <If when={props.lineage && shown()}><Rule /></If>
        <View class="min-h-7 flex-row items-center pl-2">
          <Text class="text-xs font-medium text-muted-foreground" role="header">{state().runningSideChats > 0 ? `Side chats · ${state().runningSideChats} running` : "Side chats"}</Text>
        </View>
        <Rows server={server} rows={state().sideChats} family={family} label="Side chats" />
      </If>
    </>
  );
}

/** Follows whichever chat is on screen; each chat starts with its own folded state. */
export function FamilySections(props: { chat: ChatRef; lineage: boolean; sideChats: boolean }) {
  return (
    <Each of={[props.chat]} key={chatKey}>
      {(chat) => <Sections chat={chat()} lineage={props.lineage} sideChats={props.sideChats} />}
    </Each>
  );
}
