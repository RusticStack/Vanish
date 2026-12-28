// The lines after the last row: who waits for the user, a stop that takes long, work in the
// background, and that the chat is snoozed or settled.
import { announce, computed, effect, lifecycle, linkedSignal, Scroll, signal, Text, View, type JSX } from "nsh";
import type { ChatAgent, ChatNeeds, ChatRest, ChatStop, ChatTask, ChatWaiting, ChatWatched } from "vanish-native";
import { attempt, client, timeAgo } from "../../shell/api";
import { Button, ContextMenu, cx, focusRing, HoverCard, Icon, toast, tooltip, type IconName } from "../../ui";
import { Command } from "./details";
import { MissingFolder } from "./folder";
import { openChat, opens, places } from "./links";
import { Counting, TextButton } from "./parts";
import { PullCard, pullMenu, pulls } from "./pulls";
import { once, type ChatView } from "./view";
import { openWeb } from "./web";
import { AboutAgent, AgentTime, states } from "./work";

const text = "text-xs text-muted-foreground";

/** An icon, what it is, more about it, and what can be done. */
function Line(props: { icon: IconName; tint?: string; title: string; detail?: string | null; children?: JSX.Element }) {
  return (
    <View class="min-h-6 w-full select-none flex-row items-center gap-1.5 px-1" role="status">
      <Icon name={props.icon} size="sm" class={props.tint} />
      <Text class={cx(props.detail ? "max-w-[60%] shrink-0 truncate" : "min-w-0 shrink truncate", text)}>{props.title}</Text>
      <Text class={cx("min-w-0 flex-1 truncate opacity-70", text)}>{props.detail ?? ""}</Text>
      {props.children}
    </View>
  );
}

/** An action that can be pressed once until it is done. */
function Action(props: { label: string; busy: string; run: () => Promise<unknown> }) {
  const running = signal(false);
  const press = async () => {
    if (once(running)) return;
    running.set(true);
    await props.run();
    running.set(false);
  };
  return <TextButton class="text-xs font-medium" tone={running() ? "muted" : "foreground"} label={running() ? props.busy : props.label} onPress={() => void press()} />;
}

function Stopping(props: { view: ChatView; stop: ChatStop }) {
  const force = async () => {
    let said: string | null | undefined = null;
    const done = await attempt("Could not force stop the agent", props.view.feed.forceStop(props.stop.run).then((words) => (said = words)));
    if (done && said) toast({ type: "info", title: "Turn stopped", description: said });
  };
  return (
    <Line
      icon={props.stop.unresponsive ? "triangle-alert" : "circle-stop"}
      tint={props.stop.unresponsive ? "tint-warning" : undefined}
      title={props.stop.unresponsive ? "Agent not responding to Stop" : "Stopping"}
      detail={props.stop.unresponsive ? "It may be short on memory. Force stop kills its processes." : null}
    >
      <Counting view={props.view} since={props.stop.since} />
      <If when={props.stop.unresponsive}>
        <Action label="Force stop" busy="Force stopping..." run={force} />
      </If>
    </Line>
  );
}

/** Subagents and side chats that wait for an approval or an answer. */
function Needs(props: { view: ChatView; needs: ChatNeeds }) {
  const first = () => props.needs.chats[0]!;
  const title = computed(() => props.needs.title);
  effect(() => announce(title()));
  return (
    <View class="min-h-6 w-full select-none flex-row items-center gap-1.5 px-1" role="alert">
      <Icon name={first().question ? "message-circle" : "shield-question"} size="sm" class="tint-info-foreground" />
      <Text class={cx("shrink-0", text)}>{props.needs.title}</Text>
      <View class="min-w-0 flex-1 flex-row items-center gap-1.5 overflow-hidden">
        <Each of={props.needs.chats} key={(chat) => chat.thread}>
          {(chat) => <TextButton class="text-xs" label={chat().title} hint={`Open ${chat().title}`} onPress={(event) => openChat(props.view, chat(), true, event.modifiers.control)} />}
        </Each>
      </View>
      <TextButton
        class="text-xs font-medium"
        tone="foreground"
        label={first().question ? "Open question" : "Open approval"}
        onPress={(event) => openChat(props.view, first(), true, event.modifiers.control)}
      />
    </View>
  );
}

const icons: Record<ChatTask["kind"], IconName> = { subagent: "bot", command: "terminal", monitor: "terminal", task: "circle-dashed", pullRequest: "git-pull-request" };

function Task(props: { view: ChatView; task: ChatTask }) {
  const leads = () => props.task.thread != null || props.task.link != null;
  // The command stands below, so it is not also the title.
  const title = () => (props.task.command?.command.trim() === props.task.title.trim() ? "Command" : props.task.title);
  const open = (other: boolean) => {
    if (props.task.thread != null) openChat(props.view, { thread: props.task.thread, title: props.task.title }, true, other);
    else if (props.task.link != null) void openWeb(props.view, props.task.link);
  };
  return (
    <View class="w-full">
      <View
        class={cx("min-h-6 select-none flex-row items-center gap-1.5 rounded-md px-1.5", leads() && cx("hover:bg-accent/60", focusRing))}
        role={leads() ? "button" : undefined}
        accessibilityLabel={props.task.link ? `${props.task.title}, open in browser` : props.task.title}
        onPress={leads() ? (event) => open(event.modifiers.control) : undefined}
      >
        <Icon name={icons[props.task.kind]} size="sm" />
        <Text class={cx("shrink-0", props.task.activity ? "max-w-[50%] truncate" : "min-w-0 flex-1 truncate", text)}>{title()}</Text>
        <If when={props.task.activity}>{(activity) => <Text class={cx("min-w-0 flex-1 truncate opacity-70", text)}>{activity()}</Text>}</If>
        <Text class={cx("shrink-0 text-xs", props.task.needs ? "text-info-foreground" : "text-muted-foreground")}>
          {props.task.needs === "question" ? "Open question" : props.task.needs ? "Open approval" : props.task.awaited ? "Waiting" : "Running"}
        </Text>
        <If when={props.task.startedAt != null}>
          <Counting view={props.view} since={props.task.startedAt ?? 0} />
        </If>
      </View>
      <If when={props.task.command}>
        {(command) => (
          <View class="pb-1 pl-6">
            <Command view={props.view} line={`background:${props.task.id}`} command={command()} />
          </View>
        )}
      </If>
    </View>
  );
}

/** A subagent: what it does, how it stands, and more about it under the pointer. */
function AgentTask(props: { view: ChatView; task: ChatTask; agent: ChatAgent }) {
  const link = () => (props.agent.thread ? { thread: props.agent.thread, server: props.agent.server, title: props.task.title } : null);
  const state = () => (props.task.needs === "question" ? "Open question" : props.task.needs ? "Open approval" : states[props.agent.state]);
  return (
    <ContextMenu
      class="w-full"
      items={places(props.view, link())}
      trigger={
        <HoverCard
          placement="top"
          trigger={
            <View
              class={cx("min-h-6 w-full select-none flex-row items-center gap-1.5 rounded-md px-1.5", props.agent.thread && cx("hover:bg-accent/60", focusRing))}
              role={props.agent.thread ? "button" : undefined}
              accessibilityLabel={props.agent.thread ? `Open subagent: ${props.task.title}` : props.task.title}
              accessibilityHint={state()}
              {...opens(props.view, link)}
            >
              <Icon name="bot" size="sm" />
              <Text class={cx("truncate", props.agent.detail ? "max-w-[50%] shrink-0" : "min-w-0 flex-1", text)}>{props.task.title}</Text>
              <If when={props.agent.detail}>{(detail) => <Text class={cx("min-w-0 flex-1 truncate opacity-70", text)}>{detail()}</Text>}</If>
              <Text class={cx("shrink-0 text-xs", props.task.needs ? "text-info-foreground" : props.agent.state === "failed" ? "text-destructive-foreground" : "text-muted-foreground")}>{state()}</Text>
              <AgentTime view={props.view} agent={props.agent} />
            </View>
          }
        >
          <AboutAgent view={props.view} agent={props.agent} />
        </HoverCard>
      }
    />
  );
}

const reviews: Record<string, { says: string; tone: string }> = {
  approved: { says: "Approved", tone: "text-success-foreground" },
  "changes-requested": { says: "Changes requested", tone: "text-warning-foreground" },
  "review-required": { says: "Awaiting review", tone: "text-muted-foreground" },
};
const checks: Record<string, { icon: IconName; tone: "success" | "destructive" | "warning"; says: string }> = {
  passing: { icon: "circle-check", tone: "success", says: "Checks passed" },
  failing: { icon: "circle-x", tone: "destructive", says: "Checks failing" },
  pending: { icon: "clock", tone: "warning", says: "Checks running" },
};

/** A pull request the agent waits for. */
function PullTask(props: { view: ChatView; task: ChatTask; pull: ChatWatched }) {
  const look = () => pulls[props.pull.state];
  const status = () => (props.pull.conflict ? { says: `Conflicts with ${props.pull.base}`, tone: "text-destructive-foreground" } : reviews[props.pull.review ?? ""]);
  return (
    <ContextMenu
      class="w-full"
      items={pullMenu(props.view, props.task.link!)}
      trigger={
        <HoverCard
          placement="top"
          trigger={
            <View
              class={cx("min-h-6 w-full select-none flex-row items-center gap-1.5 rounded-md px-1.5 hover:bg-accent/60", focusRing)}
              role="button"
              accessibilityLabel={`${props.pull.title}, open pull request`}
              accessibilityHint={look().word}
              onPress={() => void openWeb(props.view, props.task.link!)}
            >
              <Icon name={look().icon} size="sm" class={look().tint} />
              <Text class={cx("min-w-0 flex-1 truncate", text)}>{props.pull.title}</Text>
              <If when={status()}>{(status) => <Text class={cx("max-w-[40%] shrink-0 truncate text-xs", status().tone)}>{status().says}</Text>}</If>
              <If when={props.pull.additions != null && props.pull.deletions != null}>
                <View class="shrink-0 flex-row gap-1">
                  <Text class="text-xs text-success-foreground tabular-nums">{`+${props.pull.additions}`}</Text>
                  <Text class="text-xs text-destructive-foreground tabular-nums">{`−${props.pull.deletions}`}</Text>
                </View>
              </If>
              <If when={checks[props.pull.checks ?? ""]}>
                {(check) => <View accessible accessibilityLabel={check().says} tooltip={tooltip(check().says)}><Icon name={check().icon} size="sm" tone={check().tone} /></View>}
              </If>
            </View>
          }
        >
          <PullCard pull={props.pull} />
        </HoverCard>
      }
    />
  );
}

const sections = [
  { title: "Subagents", has: (task: ChatTask) => task.kind === "subagent" },
  { title: "Tasks", has: (task: ChatTask) => task.kind !== "subagent" && task.kind !== "pullRequest" },
  { title: "Watching pull requests", has: (task: ChatTask) => task.kind === "pullRequest" },
];

// An agent is given this long to end its work before Stop can be pressed again.
const STOPS_WITHIN = 10_000;

// These stand above the message field, with what each does right now.
const atWork = (task: ChatTask) => task.kind === "subagent" && ["queued", "running", "waiting"].includes(task.agent?.state ?? "");

/** Ends all background work. That the server took the request does not end it yet. */
function StopWork(props: { view: ChatView }) {
  const { view } = props;
  const tasks = () => [view.state().yours, view.state().waiting].flatMap((waiting) => waiting?.tasks.map((task) => task.id) ?? []);
  const stopping = computed(() => view.stopped()?.some((id) => tasks().includes(id)) ?? false);
  const stop = async () => {
    const told = once(tasks);
    view.stopped.set(told);
    if (!(await attempt("Failed to stop background work", view.feed.stop()))) return view.stopped.set(null);
    setTimeout(() => {
      if (once(view.stopped) === told) view.stopped.set(null);
    }, STOPS_WITHIN);
  };
  return (
    <TextButton
      class="text-xs font-medium"
      tone="foreground"
      // During a turn this would stop the turn, which the message field does.
      disabled={stopping() || view.state().runningRun != null}
      label={stopping() ? "Stopping..." : "Stop"}
      hint="Stop background work"
      onPress={() => void stop()}
    />
  );
}

/** Commands, monitors and subagents that go on after the turn ended. */
function Background(props: { view: ChatView; waiting: ChatWaiting; /** One Stop ends all of it, so it stands on one line only. */ stop: boolean }) {
  const open = props.view.kept(props.waiting.yours ? "yours" : "background", false);
  const listed = computed(() => props.waiting.tasks.filter((task) => !atWork(task)));
  // One task without output or a chat of its own says no more than the line.
  const more = computed(() => listed().length > 1 || listed().some((task) => task.command != null || task.thread != null || task.link != null));
  const parts = computed(() =>
    sections.flatMap(({ title, has }) => {
      const tasks = listed().filter(has);
      return tasks.length === 0 ? [] : [{ title: title === "Tasks" && tasks.every((task) => task.kind === "command") ? "Commands" : title, tasks }];
    }),
  );
  return (
    <View class="w-full">
      <Line
        icon={props.waiting.yours ? "user-alert-filled" : props.waiting.commands ? "terminal" : "circle-dashed"}
        tint={props.waiting.yours ? "tint-info-foreground" : undefined}
        title={props.waiting.title}
        detail={props.waiting.detail}
      >
        <If when={props.waiting.startedAt != null}>
          <Counting view={props.view} since={props.waiting.startedAt ?? 0} />
        </If>
        <If when={more()}>
          <TextButton
            class="text-xs font-medium"
            tone="foreground"
            label={open() ? "Hide" : "Details"}
            accessibilityLabel={open() ? "Hide background work" : "Show background work"}
            onPress={() => {
              props.view.hold();
              open.set(!open());
            }}
          />
        </If>
        <If when={props.stop}>
          <StopWork view={props.view} />
        </If>
      </Line>
      <If when={open() && more()}>
        <Scroll class="ml-2.5 max-h-96 border-l border-border" contentClass="pl-2.5" accessibilityLabel="Background work">
          <Each of={parts()} key={(part) => part.title}>
            {(part) => (
              <View class="pt-0.5" role="group" accessibilityLabel={part().title}>
                <If when={parts().length > 1}>
                  <Text class="px-1.5 pt-0.5 text-xs font-medium text-muted-foreground/75">{part().title}</Text>
                </If>
                <Each of={part().tasks} key={(task) => task.id}>
                  {(task) => (
                    <If
                      when={task().agent}
                      else={
                        <If when={task().pull} else={<Task view={props.view} task={task()} />}>
                          {(pull) => <PullTask view={props.view} task={task()} pull={pull()} />}
                        </If>
                      }
                    >
                      {(agent) => <AgentTask view={props.view} task={task()} agent={agent()} />}
                    </If>
                  )}
                </Each>
              </View>
            )}
          </Each>
        </Scroll>
      </If>
    </View>
  );
}

/** "3h", "2d": how long until then. */
const left = (ms: number) => {
  const minutes = Math.max(1, Math.ceil(ms / 60_000));
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.ceil(minutes / 60);
  return hours < 48 ? `${hours}h` : `${Math.ceil(hours / 24)}d`;
};

const actions = {
  snoozed: { icon: "alarm-clock", label: "Wake now", busy: "Waking...", failure: "Failed to wake thread" },
  settled: { icon: "circle-check", label: "Un-settle", busy: "Un-settling...", failure: "Failed to un-settle thread" },
  woke: { icon: "alarm-clock", label: "Dismiss", busy: "Dismiss", failure: "Failed to mark the thread as seen" },
} satisfies Record<ChatRest["kind"], { icon: IconName; label: string; busy: string; failure: string }>;

function Resting(props: { view: ChatView; rest: ChatRest }) {
  const now = signal(Date.now());
  effect(() => {
    if (lifecycle() === "background") return;
    now.set(Date.now());
    const timer = setInterval(() => now.set(Date.now()), 60_000);
    return () => clearInterval(timer);
  });
  effect(() => {
    const until = props.rest.kind === "snoozed" && props.rest.at != null ? props.rest.at - Date.now() : null;
    if (until === null || until > 60_000) return;
    const timer = setTimeout(() => now.set(Date.now()), Math.max(0, until) + 1);
    return () => clearTimeout(timer);
  });
  // Nobody tells when a snooze ends by itself.
  const kind = () => (props.rest.kind === "snoozed" && props.rest.at != null && props.rest.at <= now() ? "woke" : props.rest.kind);
  const title = () => {
    const at = props.rest.at;
    if (kind() === "woke") return props.rest.news ? `Woke: ${props.rest.news}` : "Woke from snooze";
    if (props.rest.untilPullRequest) return "Snoozed until the PR changes";
    if (kind() === "snoozed") return at == null ? "Snoozed" : `Snoozed, ${left(at - now())} left`;
    return at == null ? "Settled" : `Settled ${timeAgo(at, now())}`;
  };
  const action = () => actions[kind()];
  return (
    <View class="min-h-6 w-full select-none flex-row items-center gap-1.5 px-1" role="status">
      <Icon name={action().icon} size="sm" />
      <Text class={text}>{title()}</Text>
      <Text class={text}>·</Text>
      <Action label={action().label} busy={action().busy} run={() => attempt(action().failure, props.view.feed.resume())} />
    </View>
  );
}

// Words about loading come only when it takes long.
const PATIENCE = 400;

/** What is shown is from the last time, and the new state is on its way or does not come. */
function Syncing(props: { view: ChatView }) {
  const behind = computed(() => {
    const state = props.view.state();
    const connection = client().connections().find((one) => one.server === props.view.chat.server);
    // Without a connection the message field says so.
    return state.loaded && !state.live && !state.deleted && connection?.connected === true;
  });
  const late = linkedSignal(() => (behind(), false));
  effect(() => {
    if (!behind()) return;
    const timer = setTimeout(() => late.set(true), PATIENCE);
    return () => clearTimeout(timer);
  });
  const failed = computed(() => props.view.state().error != null);
  return (
    <If when={late()}>
      <Line icon={failed() ? "circle-alert" : "refresh-cw"} title={failed() ? "Could not sync messages" : "Syncing messages..."} detail={props.view.state().error}>
        <If when={failed()}>
          <Button variant="outline" size="xs" label="Retry" onPress={() => props.view.feed.reload()} />
        </If>
      </Line>
    </If>
  );
}

export function Now(props: { view: ChatView }) {
  const state = () => props.view.state();
  // One line for what needs the user, one for what goes on. A stop without an answer is the
  // first, one in progress the second.
  const dead = () => state().stop?.unresponsive === true;
  const yours = () => (dead() ? null : state().yours);
  const waiting = () => (state().stop && !dead() ? null : state().waiting);
  return (
    <>
      <Syncing view={props.view} />
      <If when={dead() || yours() ? null : state().needs}>{(needs) => <Needs view={props.view} needs={needs()} />}</If>
      <If when={state().stop}>{(stop) => <Stopping view={props.view} stop={stop()} />}</If>
      <If when={yours()}>{(yours) => <Background view={props.view} waiting={yours()} stop={!waiting()} />}</If>
      <If when={waiting()}>{(waiting) => <Background view={props.view} waiting={waiting()} stop />}</If>
      <If when={state().rest}>{(rest) => <Resting view={props.view} rest={rest()} />}</If>
      <If when={state().missing}>{(folder) => <MissingFolder view={props.view} folder={folder()} />}</If>
    </>
  );
}
