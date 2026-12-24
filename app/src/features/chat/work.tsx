// What the agent did: one line for each step, groups of steps, and the line of what runs now.
import { Text, View } from "nsh";
import type { ChatAgent, ChatAgents, ChatFailure, ChatFold, ChatGroup, ChatLine, ChatLive, ChatMarker, ChatThinking, ChatWork, ChatWorking } from "vanish-native";
import { Button, cx, Icon, ProviderIcon, Spinner, tooltip } from "../../ui";
import { Detail } from "./details";
import { openChat, openWeb } from "./links";
import { clock, elapsed, LineIcon, looks, prose, TextButton, Time } from "./parts";
import { act, type ChatView } from "./view";

const row = "min-h-6 w-full flex-row items-start gap-1.5 rounded-md px-0.5 py-0.5";
const focus = "focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/70";

function Chevron(props: { open: boolean }) {
  return (
    <View class={cx("h-6 w-4 shrink-0 items-center justify-center", !props.open && "opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100")}>
      <Icon name="chevron-right" size="xs" class={cx("transition-transform duration-200 motion-reduce:transition-none", props.open && "rotate-90")} />
    </View>
  );
}

/** Times and arrows appear with the pointer or the focus. */
const HoverTime = (props: { line: { time?: ChatLine["time"] } }) => (
  <If when={props.line.time}>{(time) => <Time time={time()} class="hidden h-6 justify-center pr-1 group-hover:flex group-focus-visible:flex" />}</If>
);

export function Line(props: { view: ChatView; line: ChatLine; inset?: boolean }) {
  const look = () => looks[props.line.look];
  const wraps = () => props.line.look === "error" || props.line.look === "warning" || props.line.chats.length > 0;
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
        <LineIcon name={props.line.icon} tint={look().icon} />
        <Text class={cx("min-w-0 shrink", prose, look().text, wraps() ? "py-px" : "truncate")}>{props.line.label}</Text>
        <If when={props.line.answer}>{(answer) => <Text class={cx("min-w-0 shrink truncate", prose, props.line.open ? "text-muted-foreground" : "text-foreground")}>{answer()}</Text>}</If>
        <Each of={props.line.chats} key={(chat) => chat.thread}>
          {(chat) => (
            <TextButton
              class="text-sm"
              tone="foreground"
              label={chat().title ?? "Open thread"}
              hint={chat().title ? `Open thread ${chat().title}` : "Open thread"}
              onPress={() => openChat(props.view, chat().thread, chat().title, true)}
            />
          )}
        </Each>
        <If when={props.line.link}>{(link) => <Button variant="ghost-muted" size="icon-xs" icon="external-link" accessibilityLabel="Open in browser" hint={link()} onPress={() => void openWeb(link())} />}</If>
        <View class="flex-1" />
        <HoverTime line={props.line} />
        <If when={props.line.expandable}><Chevron open={props.line.open} /></If>
      </View>
      <If when={props.line.open ? props.line.detail : null}>{(detail) => <Detail view={props.view} line={props.line.id} detail={detail()} />}</If>
    </View>
  );
}

export function Work(props: { view: ChatView; work: ChatWork }) {
  return (
    <View class="w-full" role="group" accessibilityLabel={props.work.grouped ? "Tool calls" : "Activity"}>
      <Each of={props.work.lines} key={(line) => line.id}>
        {(line) => <Line view={props.view} line={line()} inset={props.work.grouped} />}
      </Each>
    </View>
  );
}

export function Group(props: { view: ChatView; group: ChatGroup }) {
  return (
    <View
      class={cx("select-none", row, focus)}
      role="button"
      accessibilityLabel={props.group.failed ? `${props.group.label}, tool call failed` : props.group.label}
      accessibilityState={{ expanded: props.group.open }}
      onPress={() => props.view.toggle("group", props.group.group)}
    >
      <LineIcon name={props.group.icon} tint={props.group.failed ? looks.failedCall.icon : undefined} />
      <Text class={cx("min-w-0 flex-1 truncate text-muted-foreground", prose)}>{props.group.label}</Text>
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
        <LineIcon name={props.live.icon} tint={props.live.failed ? looks.failedCall.icon : props.live.active ? "tint-foreground" : undefined} />
        <Text class={cx("min-w-0 flex-1 truncate", prose, props.live.active && !props.live.failed ? "text-foreground" : "text-muted-foreground")}>{props.live.label}</Text>
      </View>
    </View>
  );
}

export function Thinking(props: { view: ChatView; thinking: ChatThinking }) {
  return (
    <View
      class={cx("select-none", row, props.thinking.group && focus)}
      role={props.thinking.group ? "button" : undefined}
      accessibilityState={props.thinking.group ? { expanded: props.thinking.open } : undefined}
      onPress={props.thinking.group ? () => props.view.toggle("group", props.thinking.group!) : undefined}
    >
      <If when={props.thinking.label !== ""}><LineIcon name={props.thinking.label ? "bot" : "brain"} tint="tint-foreground" /></If>
      <Text class={cx("min-w-0 flex-1 truncate text-foreground", prose)}>{props.thinking.label ?? "Thinking"}</Text>
    </View>
  );
}

function Running(props: { since: number; before: string }) {
  const now = clock();
  return <Text class="text-sm text-muted-foreground tabular-nums">{`${props.before} ${elapsed(now() - props.since)}`}</Text>;
}

/** The line under the last step while the agent works. */
export function Working(props: { view: ChatView; working: ChatWorking }) {
  return (
    <View class="mb-2 mt-1 min-h-6 w-full select-none flex-row items-center gap-1.5 border-b border-border px-1 pb-1">
      <If when={props.working.compacting}><Icon name="minimize-2" size="xs" /></If>
      <If when={props.working.startedAt != null} else={<Text class="text-sm text-muted-foreground">{props.working.compacting ? "Compacting…" : "Working..."}</Text>}>
        <Running since={props.working.startedAt ?? 0} before={props.working.compacting ? "Compacting for" : "Working for"} />
      </If>
      <If when={props.working.agents}>
        {(agents) => (
          <View
            role="button"
            class="flex-row items-center gap-1 rounded-md px-1 focus-visible:ring-2 focus-visible:ring-ring"
            accessibilityState={{ expanded: props.working.open }}
            onPress={() => props.working.group && props.view.toggle("group", props.working.group)}
          >
            <Text class="text-sm text-muted-foreground hover:text-foreground">{`· ${agents()} active agent${agents() === 1 ? "" : "s"}`}</Text>
            <Icon name={props.working.open ? "chevron-down" : "chevron-right"} size="sm" />
          </View>
        )}
      </If>
    </View>
  );
}

/** "Worked for 2m 5s": opens what the turn did. */
export function TurnFold(props: { view: ChatView; fold: ChatFold; attempt?: boolean }) {
  const agents = () => (!props.fold.open && props.fold.agents > 0 ? ` · ${props.fold.agents} active agent${props.fold.agents === 1 ? "" : "s"}` : "");
  return (
    <View class="mt-1 w-full select-none flex-row border-b border-border pb-1">
      <View
        role="button"
        class="group flex-row items-center gap-1 rounded-md px-1 focus-visible:ring-2 focus-visible:ring-ring"
        accessibilityState={{ expanded: props.fold.open }}
        accessibilityLabel={props.fold.label + agents()}
        onPress={() => props.view.toggle(props.attempt ? "attempt" : "turn", props.fold.fold)}
      >
        <If when={props.attempt}><Icon name={props.fold.open ? "chevron-down" : "chevron-right"} size="sm" /></If>
        <Text class="text-sm text-muted-foreground tabular-nums group-hover:text-foreground">{props.fold.label + agents()}</Text>
        <If when={props.attempt} else={<Icon name={props.fold.open ? "chevron-down" : "chevron-right"} size="sm" />}><Text class="pl-1 text-xs text-muted-foreground">Cut off by a steer</Text></If>
      </View>
    </View>
  );
}

const RetryButton = (props: { view: ChatView; run: string }) => (
  <Button variant="outline" size="xs" icon="rotate-ccw" label="Retry" onPress={() => void act(props.view, "Could not retry.", props.view.feed.retry(props.run))} />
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
          <If when={props.failure.verifyUrl}>{(verifyUrl) => <Button variant="outline" size="xs" trailingIcon="external-link" label="Verify Google account" onPress={() => void openWeb(verifyUrl())} />}</If>
          <If when={props.failure.retryRun}>{(retryRun) => <RetryButton view={props.view} run={retryRun()} />}</If>
        </View>
      </If>
    </View>
  );
}

/** Forks, handoffs, compaction, created chats, stopped turns: one line without a detail to open. */
export function Marker(props: { view: ChatView; marker: ChatMarker }) {
  const open = () => props.marker.chat && openChat(props.view, props.marker.chat.thread, props.marker.chat.title, false);
  return (
    <If
      when={props.marker.card && props.marker.chat}
      else={
        <View
          class={cx("group select-none", row, "py-1", props.marker.chat && focus)}
          role={props.marker.chat ? "button" : undefined}
          accessibilityLabel={props.marker.action ?? undefined}
          tooltip={props.marker.action ? tooltip(props.marker.action) : undefined}
          onPress={props.marker.chat ? open : undefined}
        >
          <LineIcon name={props.marker.icon} tint={props.marker.failed ? "tint-destructive" : undefined} />
          <Text class={cx("shrink-0", prose, props.marker.failed ? "text-destructive-foreground" : "text-muted-foreground", props.marker.chat && "group-hover:text-foreground")}>{props.marker.label}</Text>
          <If when={props.marker.detail}>{(detail) => <Text class={cx("min-w-0 shrink opacity-70", prose, props.marker.failed ? "text-destructive-foreground" : "text-muted-foreground")}>{detail()}</Text>}</If>
          <If when={props.marker.retryRun}>{(retryRun) => <RetryButton view={props.view} run={retryRun()} />}</If>
        </View>
      }
    >
      <View class="w-full select-none flex-row items-center gap-3 rounded-lg border border-border p-3">
        <View class="size-9 items-center justify-center rounded-lg bg-muted">
          <Icon name="message-square" />
        </View>
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{props.marker.chat?.title ?? "Created thread"}</Text>
        <Button variant="outline" size="xs" label="Open chat" onPress={open} />
      </View>
    </If>
  );
}

const states: Record<ChatAgent["state"], string> = {
  queued: "Queued",
  running: "Running",
  waiting: "Waiting",
  idle: "Idle · resumable",
  completed: "Completed",
  failed: "Failed",
  stopped: "Stopped",
};
export const agentRuns = (agent: ChatAgent) => agent.state === "queued" || agent.state === "running" || agent.state === "waiting";

const Counting = (props: { since: number }) => {
  const now = clock();
  return <Text class="text-xs text-muted-foreground tabular-nums">{elapsed(now() - props.since)}</Text>;
};

const Took = (props: { ms: number | null }) => <Text class="text-xs text-muted-foreground tabular-nums">{props.ms === null ? "" : elapsed(props.ms)}</Text>;

export function AgentTime(props: { agent: ChatAgent }) {
  const since = () => props.agent.startedAt ?? 0;
  return (
    <If when={props.agent.startedAt != null}>
      <If when={agentRuns(props.agent)} else={<Took ms={props.agent.endedAt == null ? null : props.agent.endedAt - since()} />}>
        <Counting since={since()} />
      </If>
    </If>
  );
}

const providers = ["claude", "codex", "antigravity"] as const;
export const providerOf = (name: string) => providers.find((provider) => provider === name) ?? null;

function AgentLine(props: { view: ChatView; agent: ChatAgent }) {
  const provider = () => providerOf(props.agent.provider);
  return (
    <View
      class={cx("select-none", row, props.agent.thread && focus)}
      role={props.agent.thread ? "button" : undefined}
      accessibilityLabel={`Open ${props.agent.title}`}
      accessibilityHint={props.agent.needs ?? states[props.agent.state]}
      onPress={props.agent.thread ? (event) => openChat(props.view, props.agent.thread!, props.agent.title, true, event.modifiers.control) : undefined}
    >
      <LineIcon name="bot">
        <If when={provider()} else={<Icon name="bot" />}>
          {(known) => <ProviderIcon provider={known()} size="sm" />}
        </If>
      </LineIcon>
      <Text class={cx("max-w-[50%] shrink-0 truncate font-medium text-foreground", prose)}>{props.agent.title}</Text>
      <If when={props.agent.needs} else={<Text class={cx("min-w-0 flex-1 truncate", prose, props.agent.state === "failed" ? "text-destructive-foreground" : "text-muted-foreground")}>{props.agent.detail ?? ""}</Text>}>
        {(needs) => <Text class="min-w-0 flex-1 truncate pt-1 text-xs text-warning-foreground">{needs()}</Text>}
      </If>
      <View class="h-6 shrink-0 flex-row items-center gap-2 pr-1">
        <AgentTime agent={props.agent} />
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
