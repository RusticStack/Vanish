// What the agent did: one line for each step, groups of steps, and the line of what runs now.
import { computed, List, signal, Text, View, windowSize, type PressEvent } from "nsh";
import type { ChatAgent, ChatAgents, ChatFailure, ChatFold, ChatGroup, ChatHandoff, ChatLine, ChatLive, ChatMarker, ChatModel, ChatSetup, ChatThinking, ChatWork, ChatWorking } from "vanish-native";
import { attempt, findThread } from "../../shell/api";
import { doing } from "../../shell/window-title";
import { Button, ContextMenu, cx, focusRing, HoverCard, Icon, onPhone, phone, Popover, ProviderIcon, Spinner, tooltip } from "../../ui";
import { openAgents } from "../subagents/data";
import { AgentCard } from "../subagents/parts";
import { Detail } from "./details";
import { openChat, opens, places, serverLabel } from "./links";
import { Counting, Follow, LineIcon, looks, prose, TextButton, Time, took, ToolIcon } from "./parts";
import { Setup } from "./setup";
import { SignInActions, SignInCard } from "./sign-in";
import { once, type ChatView } from "./view";
import { openWeb } from "./web";

const row = cx("min-h-6 w-full flex-row items-start gap-1.5 rounded-md px-0.5 py-0.5", phone("min-h-10 py-2"));
const focus = "focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/70";

function Chevron(props: { open: boolean }) {
  return (
    <View class={cx("h-6 w-4 shrink-0 items-center justify-center", !props.open && !onPhone() && "opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100")}>
      <Icon name="chevron-right" size="xs" class={cx("transition-transform duration-200 motion-reduce:transition-none", props.open && "rotate-90")} />
    </View>
  );
}

/** Times and arrows appear with the pointer or the focus. */
const HoverTime = (props: { line: { time?: ChatLine["time"] } }) => (
  <If when={props.line.time}>{(time) => <Time time={time()} class="hidden h-6 justify-center pr-1 group-hover:flex group-focus-visible:flex" />}</If>
);

/** A tool's own picture takes no color that says the call failed. */
const FailedLogo = (props: { shown: boolean }) => (
  <If when={props.shown}><View class="h-6 shrink-0 justify-center"><Icon name="x" size="xs" class={looks.failedCall.icon} /></View></If>
);

function Step(props: { view: ChatView; line: ChatLine; inset?: boolean; onDetail?: (height: number) => void }) {
  const look = () => looks[props.line.look];
  // Nothing opens the rest of a line without a detail, and every chat's name is a link.
  const wraps = () => props.line.look === "error" || props.line.look === "warning" || props.line.chats.length > 0 || !props.line.expandable;
  return (
    <View class={cx("w-full", props.inset && "pl-4")}>
      <View
        class={cx("group select-none", row, props.line.expandable && focus)}
        role={props.line.expandable ? "button" : undefined}
        accessible
        accessibilityLabel={`${props.line.label}${props.line.answer ? `: ${props.line.answer}` : ""}${props.line.look === "failedCall" ? ", tool call failed" : ""}`}
        accessibilityState={props.line.expandable ? { expanded: props.line.open } : undefined}
        onPress={props.line.expandable ? () => props.view.toggle("line", props.line.id) : undefined}
      >
        <ToolIcon logo={props.line.logo} name={props.line.icon} tint={look().icon} />
        <FailedLogo shown={props.line.look === "failedCall" && props.line.logo != null} />
        <Text class={cx("min-w-0 shrink", prose, look().text, wraps() ? "py-px" : "truncate")}>{props.line.label}</Text>
        <If when={props.line.answer}>{(answer) => <Text class={cx("min-w-0 shrink truncate", prose, props.line.open ? "text-muted-foreground" : "text-foreground")}>{answer()}</Text>}</If>
        <If when={props.line.beforeChats}>{(before) => <Text class={cx("shrink-0 text-muted-foreground", prose)}>{before()}</Text>}</If>
        <Each of={props.line.chats} key={(chat) => chat.thread}>
          {(chat) => (
            <TextButton
              class={cx(prose, "py-px")}
              tone="foreground"
              label={chat().title ?? "Open thread"}
              hint={chat().title ? `Open thread ${chat().title}` : "Open thread"}
              onPress={(event) => openChat(props.view, chat(), true, event.modifiers.control)}
            />
          )}
        </Each>
        <If when={props.line.signIn}>{(signIn) => <SignInActions view={props.view} line={props.line.id} signIn={signIn()} />}</If>
        <If when={props.line.link}>{(link) => <Button variant="ghost-muted" size="icon-xs" icon="external-link" accessibilityLabel="Open in browser" hint={link()} onPress={() => void openWeb(props.view, link())} />}</If>
        <View class="flex-1" />
        <HoverTime line={props.line} />
        <If when={props.line.expandable}><Chevron open={props.line.open} /></If>
      </View>
      <If when={props.line.open ? props.line.detail : null}>
        {(detail) => (
          <View onLayout={(event) => props.onDetail?.(event.bounds.size.height)}>
            <Detail view={props.view} line={props.line.id} detail={detail()} />
          </View>
        )}
      </If>
    </View>
  );
}

function Line(props: { view: ChatView; line: ChatLine; inset?: boolean; onDetail?: (height: number) => void }) {
  return (
    <If
      when={props.line.agent}
      else={
        <If when={props.line.signIn?.requested ? props.line.signIn : null} else={<Step view={props.view} line={props.line} inset={props.inset} onDetail={props.onDetail} />}>
          {(signIn) => <SignInCard view={props.view} line={props.line.id} signIn={signIn()} />}
        </If>
      }
    >
      {(agent) => <AgentLine view={props.view} agent={agent()} />}
    </If>
  );
}

const LINE = onPhone() ? 40 : 28;
const MOST = 288;
const most = () => Math.min(MOST, windowSize().height / 2);

/** Many steps in a box that scrolls. It grows by what is open in it, and follows new steps while its end is shown. */
function Steps(props: { view: ChatView; lines: readonly ChatLine[]; first: string }) {
  const heights = signal<Readonly<Record<string, number>>>({});
  const opened = () => props.lines.reduce((sum, line) => sum + (line.open ? (heights()[line.id] ?? 0) : 0), 0);
  const place = props.view.kept(`steps:${props.first}`, 0);
  return (
    <List
      each={props.lines}
      keyExtractor={(line) => line.id}
      style={{ height: most() + opened() }}
      estimatedItemSize={LINE}
      fadingEdgeLength={{ start: 20, end: 20 }}
      contentOffset={{ y: once(place) }}
      maintainVisibleContentPosition={{ autoscrollToBottomThreshold: LINE }}
      accessibilityLabel="Tool calls"
      onScroll={(event) => place.set(event.offset.y)}
    >
      {(line) => <Line view={props.view} line={line()} inset onDetail={(height) => heights.set({ ...once(heights), [once(line).id]: height })} />}
    </List>
  );
}

export function Work(props: { view: ChatView; work: ChatWork }) {
  // A box for one line more than fits would hide less than it costs.
  const long = () => props.work.grouped && !props.work.thoughts && props.work.lines.length * LINE > most() + 2 * LINE;
  return (
    <If
      when={props.work.thoughts}
      else={
        <If
          when={long()}
          else={
            <View class="w-full" role="group" accessibilityLabel={props.work.grouped ? "Tool calls" : "Activity"}>
              <Each of={props.work.lines} key={(line) => line.id}>
                {(line) => <Line view={props.view} line={line()} inset={props.work.grouped} />}
              </Each>
            </View>
          }
        >
          <Each of={[props.work.lines[0]!.id]} key={(id) => id}>
            {(first) => <Steps view={props.view} lines={props.work.lines} first={once(first)} />}
          </Each>
        </If>
      }
    >
      <Follow live={props.view.state().working && props.work.thinking} class="max-h-96" contentClass="gap-2" label="Thoughts">
        <Each of={props.work.lines} key={(line) => line.id}>
          {(line) => <If when={line().detail}>{(detail) => <Detail view={props.view} line={line().id} detail={detail()} />}</If>}
        </Each>
      </Follow>
    </If>
  );
}

export function Group(props: { view: ChatView; group: ChatGroup }) {
  return (
    <View
      class={cx("group select-none", row, focus)}
      role="button"
      accessibilityLabel={props.group.failed ? `${props.group.label}, tool call failed` : props.group.label}
      accessibilityState={{ expanded: props.group.open }}
      onPress={() => props.view.toggle("group", props.group.group)}
    >
      <ToolIcon logo={props.group.logo} name={props.group.icon} tint={props.group.failed ? looks.failedCall.icon : undefined} />
      <FailedLogo shown={props.group.failed && props.group.logo != null} />
      <Text class={cx("min-w-0 flex-1 truncate text-muted-foreground", prose)}>{props.group.label}</Text>
      <HoverTime line={props.group} />
    </View>
  );
}

export function Live(props: { view: ChatView; live: ChatLive }) {
  return (
    <View
      class={cx("select-none", focus, "w-full rounded-md")}
      role="button"
      accessibilityLabel={`${props.live.thought ? `${props.live.thought} ` : ""}${props.live.label}${props.live.failed ? ", tool call failed" : ""}`}
      accessibilityState={{ expanded: props.live.open }}
      onPress={() => props.view.toggle("group", props.live.group)}
    >
      <If when={props.live.thought && !props.live.open}>
        <View class={row}>
          <LineIcon name="brain" />
          <Text class={cx("line-clamp-4 min-w-0 flex-1 text-muted-foreground", prose)}>{props.live.thought}</Text>
        </View>
      </If>
      <View class={row}>
        <ToolIcon logo={props.live.logo} name={props.live.icon} tint={props.live.failed ? looks.failedCall.icon : props.live.active ? "tint-foreground" : undefined} />
        <FailedLogo shown={props.live.failed && props.live.logo != null} />
        <Text class={cx("min-w-0 flex-1 truncate", prose, props.live.active && !props.live.failed ? "text-foreground" : "text-muted-foreground")}>{props.live.label}</Text>
      </View>
    </View>
  );
}

export function Thinking(props: { view: ChatView; thinking: ChatThinking }) {
  const starting = () => props.view.state().starting;
  return (
    <View
      class={cx("select-none", row, props.thinking.group && focus)}
      role={props.thinking.group ? "button" : undefined}
      accessibilityState={props.thinking.group ? { expanded: props.thinking.open } : undefined}
      onPress={props.thinking.group ? () => props.view.toggle("group", props.thinking.group!) : undefined}
    >
      <If when={starting()?.provider} else={<LineIcon name={props.thinking.label ? "bot" : "brain"} tint="tint-foreground" />}>
        {(provider) => (
          <LineIcon name="bot">
            <ProviderIcon provider={provider()} size="sm" />
          </LineIcon>
        )}
      </If>
      <Text class={cx("min-w-0 flex-1 truncate text-foreground", prose)}>{starting()?.label ?? props.thinking.label ?? props.thinking.preview ?? "Thinking"}</Text>
    </View>
  );
}

const count = (agents: number) => `${agents} active agent${agents === 1 ? "" : "s"}`;

/** A setup script that goes on beside the agent. */
function SetupChip(props: { view: ChatView; setup: ChatSetup }) {
  const script = () => props.setup.stages.find((stage) => stage.status === "running")?.label ?? "Setup script";
  return (
    <Popover
      align="end"
      width="lg"
      padding="compact"
      trigger={
        <View
          role="button"
          class={cx("h-5 shrink-0 flex-row items-center gap-1 rounded-sm px-1.5 hover:bg-accent", focusRing)}
          accessibilityLabel={`Background setup is still running: ${script()}. Show setup progress.`}
        >
          <Spinner size="sm" tone="muted" label="Background setup" />
          <Text class="text-2xs text-muted-foreground">Background setup</Text>
        </View>
      }
    >
      <Setup view={props.view} setup={props.setup} />
    </Popover>
  );
}

/** The line under the last step while the agent works. */
export function Working(props: { view: ChatView; working: ChatWorking }) {
  const said = () => (props.working.preparing ? "Setting up worktree…" : props.working.startedAt != null ? null : props.working.compacting ? "Compacting…" : "Working...");
  const words = () => (
    <>
      <If when={props.working.compacting}><Icon name="minimize-2" size="xs" /></If>
      <If when={said()} else={<Counting view={props.view} class="text-sm" since={props.working.startedAt ?? 0} before={props.working.compacting ? "Compacting for " : "Working for "} />}>
        {(said) => <Text class="text-sm text-muted-foreground">{said()}</Text>}
      </If>
    </>
  );
  return (
    <View class="mb-2 mt-1 min-h-6 w-full select-none flex-row items-center gap-1.5 border-b border-border px-1 pb-1">
      <If when={props.working.group} else={words()}>
        {(group) => (
          <View
            role="button"
            class={cx("group flex-row items-center gap-1 rounded-md focus-visible:ring-2 focus-visible:ring-ring", phone("min-h-10"))}
            accessibilityState={{ expanded: props.working.open }}
            onPress={() => props.view.toggle("group", group())}
          >
            {words()}
            <If when={props.working.open ? 0 : props.working.agents}>
              {(agents) => <Text class="text-sm text-muted-foreground group-hover:text-foreground">{`· ${count(agents())}`}</Text>}
            </If>
            <Icon name={props.working.open ? "chevron-down" : "chevron-right"} size="sm" />
          </View>
        )}
      </If>
      <If when={props.working.setup}>
        {(setup) => (
          <>
            <View class="flex-1" />
            <SetupChip view={props.view} setup={setup()} />
          </>
        )}
      </If>
    </View>
  );
}

/** "Worked for 2m 5s": opens what the turn did. */
export function TurnFold(props: { view: ChatView; fold: ChatFold; attempt?: boolean }) {
  const agents = () => (!props.fold.open && props.fold.agents > 0 ? ` · ${count(props.fold.agents)}` : "");
  return (
    <View class="mt-1 w-full select-none flex-row border-b border-border pb-1">
      <View
        role="button"
        class={cx("group flex-row items-center gap-1 rounded-md px-1 focus-visible:ring-2 focus-visible:ring-ring", phone("min-h-12"))}
        accessibilityState={{ expanded: props.fold.open }}
        accessibilityLabel={props.fold.label + agents()}
        onPress={() => props.view.toggle(props.attempt ? "attempt" : "turn", props.fold.fold)}
      >
        <Text class="text-sm text-muted-foreground tabular-nums group-hover:text-foreground">{props.fold.label + agents()}</Text>
        <If when={props.attempt}><Text class="pl-1 text-xs text-muted-foreground">Cut off by a steer</Text></If>
        <Icon name={props.fold.open ? "chevron-down" : "chevron-right"} size="sm" />
      </View>
    </View>
  );
}

const RetryButton = (props: { view: ChatView; run: string }) => (
  <Button variant="outline" size="xs" icon="rotate-ccw" label="Retry" onPress={() => void attempt("Could not retry", props.view.feed.retry(props.run))} />
);

/** An error or a limit that ended the turn. */
export function Failure(props: { view: ChatView; failure: ChatFailure }) {
  return (
    <View class="w-full gap-1 py-0.5" role="alert">
      <View class="flex-row items-start gap-1.5 px-0.5">
        <LineIcon name="circle-alert" tint={props.failure.limit ? "tint-warning" : "tint-destructive"} />
        <Text class={cx("min-w-0 flex-1 font-medium", prose, props.failure.limit ? "text-warning-foreground" : "text-destructive-foreground")}>{props.failure.label}</Text>
        <Time time={props.failure.time} class="h-6 justify-center" />
      </View>
      <If when={props.failure.message}>{(message) => <Text class={cx("pl-[30px] text-foreground/80", prose)}>{message()}</Text>}</If>
      <If when={props.failure.verifyUrl || props.failure.retryRun}>
        <View class="select-none flex-row gap-2 pl-[30px] pt-1">
          <If when={props.failure.verifyUrl}>{(verifyUrl) => <Button variant="outline" size="xs" trailingIcon="external-link" label="Verify Google account" onPress={() => void openWeb(props.view, verifyUrl())} />}</If>
          <If when={props.failure.retryRun}>{(retryRun) => <RetryButton view={props.view} run={retryRun()} />}</If>
        </View>
      </If>
    </View>
  );
}

/** The colors of the vendors' own marks. */
const providerInk = { claude: "text-[#d97757]", codex: "text-foreground", antigravity: "text-[#5b87bf]", devin: "text-foreground", grok: "text-foreground" } as const;

const ModelName = (props: { model: ChatModel; more?: boolean }) => (
  <View class="shrink-0 flex-row items-center gap-1" tooltip={tooltip(props.model.hint)}>
    <If when={props.model.provider}>{(provider) => <ProviderIcon provider={provider()} size="sm" />}</If>
    <Text class={cx("font-medium", prose, props.model.provider ? providerInk[props.model.provider] : "text-foreground")}>{props.model.name}</Text>
    <If when={props.more}><Text class={cx("text-muted-foreground", prose)}>,</Text></If>
  </View>
);

/** Which models handed the chat over, to which. */
export const Handoff = (props: { handoff: ChatHandoff }) => (
  <View class="min-w-0 shrink flex-row flex-wrap items-center gap-x-1.5">
    <Each of={props.handoff.from} key={(model) => model.hint}>{(model, at) => <ModelName model={model()} more={at() < props.handoff.from.length - 1} />}</Each>
    <If when={props.handoff.from.length > 0}><Icon name="arrow-right" size="xs" /></If>
    <ModelName model={props.handoff.to} />
  </View>
);

const ends = { done: "Done", failed: "Failed", idle: null, running: null } as const;

/** What a chat that this one started is doing, for as long as the server lists it. */
function Progress(props: { view: ChatView; chat: NonNullable<ChatMarker["chat"]> }) {
  const thread = computed(() => findThread({ server: props.chat.server ?? props.view.chat.server, thread: props.chat.thread }));
  const now = computed(() => {
    const chat = thread();
    if (!chat) return null;
    const works = doing(chat);
    const word = works ?? ends[chat.status];
    if (!word) return null;
    return { word, ink: works ? "text-info-foreground" : chat.status === "failed" ? "text-destructive-foreground" : "text-muted-foreground" };
  });
  return <If when={now()}>{(now) => <Text class={cx("shrink-0 text-xs", now().ink)}>{now().word}</Text>}</If>;
}

/** Forks, handoffs, compaction, created chats, stopped turns: one line without a detail to open. */
export function Marker(props: { view: ChatView; marker: ChatMarker }) {
  const open = (event?: PressEvent) => {
    if (props.marker.chat) openChat(props.view, props.marker.chat, false, event?.modifiers.control);
  };
  const words = () => (props.marker.failed ? "text-destructive-foreground" : "text-muted-foreground");
  return (
    <If
      when={props.marker.card && props.marker.chat}
      else={
        <View class={cx("select-none", row, "py-1")}>
          <LineIcon name={props.marker.icon} tint={props.marker.failed ? "tint-destructive" : undefined} />
          <Text class={cx("shrink-0", prose, words())}>{props.marker.label}</Text>
          <If when={props.marker.handoff}>{(handoff) => <Handoff handoff={handoff()} />}</If>
          <If when={props.marker.detail}>{(detail) => <Text class={cx("min-w-0 shrink opacity-70", prose, words())}>{detail()}</Text>}</If>
          <If when={props.marker.chat}>
            {(chat) => (
              <TextButton
                class={prose}
                tone="foreground"
                label={(props.marker.named ? chat().title : null) ?? props.marker.action ?? "Open thread"}
                hint={props.marker.named ? (props.marker.action ?? undefined) : (chat().title ?? undefined)}
                onPress={open}
              />
            )}
          </If>
          <If when={props.marker.retryRun}>{(retryRun) => <RetryButton view={props.view} run={retryRun()} />}</If>
        </View>
      }
    >
      <View class="w-full select-none flex-row items-center gap-3 rounded-lg border border-border p-3">
        <View class="size-9 items-center justify-center rounded-lg bg-muted">
          <Icon name="message-square" />
        </View>
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{props.marker.chat?.title ?? props.marker.label}</Text>
        <If when={props.marker.chat}>{(chat) => <Progress view={props.view} chat={chat()} />}</If>
        <Button variant="outline" size="xs" label="Open chat" onPress={open} />
      </View>
    </If>
  );
}

export const states: Record<ChatAgent["state"], string> = {
  queued: "Queued",
  running: "Running",
  waiting: "Waiting",
  idle: "Idle · resumable",
  completed: "Completed",
  failed: "Failed",
  stopped: "Stopped",
};
const agentRuns = (agent: ChatAgent) => agent.state === "queued" || agent.state === "running" || agent.state === "waiting";

export function AgentTime(props: { view: ChatView; agent: ChatAgent }) {
  const since = () => props.agent.startedAt ?? 0;
  return (
    <If when={props.agent.startedAt != null}>
      <If
        when={agentRuns(props.agent)}
        else={<Text class="text-xs text-muted-foreground tabular-nums">{props.agent.endedAt == null ? "" : took(props.agent.endedAt - since())}</Text>}
      >
        <Counting view={props.view} since={since()} />
      </If>
    </If>
  );
}

/** What an agent runs with and how it is doing. Read when the card opens. */
export function AboutAgent(props: { view: ChatView; agent: ChatAgent }) {
  const agents = openAgents(props.view.chat);
  const known = computed(() => agents.rows.keys().map((key) => agents.rows.row(key)).find((row) => row?.thread != null && row.thread === props.agent.thread));
  return (
    <If
      when={known()}
      else={
        <View class="w-72 gap-2">
          <Text class="text-sm font-medium text-foreground">{props.agent.title}</Text>
          <Text class="text-xs text-muted-foreground">{props.agent.needs ?? states[props.agent.state]}</Text>
          <If when={props.agent.detail}>{(detail) => <Text class="line-clamp-4 text-xs text-muted-foreground">{detail()}</Text>}</If>
        </View>
      }
    >
      {(row) => <AgentCard row={row()} />}
    </If>
  );
}

function AgentLine(props: { view: ChatView; agent: ChatAgent }) {
  const link = () => (props.agent.thread ? { thread: props.agent.thread, server: props.agent.server, title: props.agent.title } : null);
  const line = (
    <View
      class={cx("select-none", row, props.agent.thread && focus)}
      role={props.agent.thread ? "button" : undefined}
      accessibilityLabel={props.agent.thread ? `Open ${props.agent.title}` : props.agent.title}
      accessibilityHint={props.agent.needs ?? states[props.agent.state]}
      {...opens(props.view, link)}
    >
      <LineIcon name="bot">
        <If when={props.agent.provider} else={<Icon name="bot" />}>
          {(known) => <ProviderIcon provider={known()} size="sm" />}
        </If>
      </LineIcon>
      <Text class={cx("max-w-[50%] shrink-0 truncate font-medium text-foreground", prose)}>{props.agent.title}</Text>
      <If when={props.agent.needs} else={<Text class={cx("min-w-0 flex-1 truncate", prose, props.agent.state === "failed" ? "text-destructive-foreground" : "text-muted-foreground")}>{props.agent.detail ?? ""}</Text>}>
        {(needs) => <Text class="min-w-0 flex-1 truncate pt-1 text-xs text-warning-foreground">{needs()}</Text>}
      </If>
      <View class="h-6 shrink-0 flex-row items-center gap-2 pr-1">
        <If when={props.agent.server}>{(server) => <Text class="max-w-40 truncate text-xs text-muted-foreground">{`on ${serverLabel(server())}`}</Text>}</If>
        <If when={props.agent.event} else={<AgentTime view={props.view} agent={props.agent} />}>
          {(event) => <Text class="text-xs text-muted-foreground tabular-nums">{event()}</Text>}
        </If>
        <If
          when={agentRuns(props.agent)}
          else={
            <Icon
              size="sm"
              name={props.agent.state === "completed" ? "check" : props.agent.state === "failed" ? "x" : "circle-stop"}
              tone={props.agent.state === "completed" ? "success" : props.agent.state === "failed" ? "destructive" : "muted"}
            />
          }
        >
          <Spinner size="sm" tone="muted" label={states[props.agent.state]} />
        </If>
      </View>
    </View>
  );
  const hovered = <HoverCard placement="top" trigger={line}><AboutAgent view={props.view} agent={props.agent} /></HoverCard>;
  return <ContextMenu class="w-full" items={places(props.view, link())} trigger={hovered} />;
}

export function Agents(props: { view: ChatView; agents: ChatAgents }) {
  return (
    <View class="w-full" role="group" accessibilityLabel="Subagents">
      <Each of={props.agents.agents} key={(agent) => agent.id}>
        {(agent) => <AgentLine view={props.view} agent={agent()} />}
      </Each>
      <If when={props.agents.group && (props.agents.hidden > 0 || props.agents.open)}>
        <Button
          variant="ghost-muted"
          size="xs"
          class="ml-6 self-start"
          label={props.agents.open ? "Show less" : `Show ${props.agents.hidden} more`}
          trailingIcon={props.agents.open ? "chevron-up" : "chevron-down"}
          expanded={props.agents.open}
          onPress={() => props.view.toggle("group", props.agents.group!)}
        />
      </If>
    </View>
  );
}
