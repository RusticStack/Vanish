// The lines after the last row: who waits for the user, a stop that takes long, work in the
// background, and that the chat is snoozed or settled.
import { announce, cleanup, computed, effect, Scroll, signal, Text, View, type JSX } from "nsh";
import type { ChatNeeds, ChatRest, ChatStop, ChatTask, ChatWaiting } from "vanish-native";
import { attempt, client, timeAgo } from "../../shell/api";
import { Button, cx, focusRing, Icon, toast, type IconName } from "../../ui";
import { Command } from "./details";
import { MissingFolder } from "./folder";
import { openChat, openWeb } from "./links";
import { Counting, TextButton } from "./parts";
import { once, type ChatView } from "./view";

const text = "text-xs text-muted-foreground";

/** An icon, what it is, more about it, and what can be done. */
function Line(props: { icon: IconName; tint?: string; title: string; detail?: string | null; children?: JSX.Element }) {
  return (
    <View class="min-h-6 w-full select-none flex-row items-center gap-1.5 px-1" role="status">
      <Icon name={props.icon} size="sm" class={props.tint} />
      <Text class={cx("shrink-0", text)}>{props.title}</Text>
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
      detail={props.stop.unresponsive && props.stop.canForce ? "It may be short on memory. Force stop kills its processes." : null}
    >
      <Counting since={props.stop.since} />
      <If when={props.stop.unresponsive && props.stop.canForce}>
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
    else if (props.task.link != null) void openWeb(props.task.link);
  };
  return (
    <View class="w-full">
      <View
        class={cx("min-h-6 select-none flex-row items-center gap-1.5 rounded-md px-1.5", leads() && cx("hover:bg-accent/60", focusRing))}
        role={leads() ? "button" : undefined}
        accessibilityLabel={props.task.link ? `${props.task.title}, open on GitHub` : props.task.title}
        onPress={leads() ? (event) => open(event.modifiers.control) : undefined}
      >
        <Icon name={icons[props.task.kind]} size="sm" />
        <Text class={cx("shrink-0", props.task.activity ? "max-w-[50%] truncate" : "min-w-0 flex-1 truncate", text)}>{title()}</Text>
        <If when={props.task.activity}>{(activity) => <Text class={cx("min-w-0 flex-1 truncate opacity-70", text)}>{activity()}</Text>}</If>
        <Text class={cx("shrink-0 text-xs", props.task.needs ? "text-info-foreground" : "text-muted-foreground")}>
          {props.task.needs === "question" ? "Open question" : props.task.needs ? "Open approval" : props.task.awaited ? "Waiting" : "Running"}
        </Text>
        <If when={props.task.startedAt != null}>
          <Counting since={props.task.startedAt ?? 0} />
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

const sections = [
  { title: "Subagents", has: (task: ChatTask) => task.kind === "subagent" },
  { title: "Tasks", has: (task: ChatTask) => task.kind !== "subagent" && task.kind !== "pullRequest" },
  { title: "Watching pull requests", has: (task: ChatTask) => task.kind === "pullRequest" },
];

// An agent is given this long to end its work before Stop can be pressed again.
const STOPS_WITHIN = 10_000;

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
  // One task without output or a chat of its own says no more than the line.
  const more = computed(() => props.waiting.tasks.length > 1 || props.waiting.tasks.some((task) => task.command != null || task.thread != null || task.link != null));
  const parts = computed(() =>
    sections.flatMap(({ title, has }) => {
      const tasks = props.waiting.tasks.filter(has);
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
          <Counting since={props.waiting.startedAt ?? 0} />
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
                  {(task) => <Task view={props.view} task={task()} />}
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
  const timer = setInterval(() => now.set(Date.now()), 60_000);
  cleanup(() => clearInterval(timer));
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
    if (kind() === "woke") return "Woke from snooze";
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
    const connection = client().connections().find((one) => one.server === props.view.chat?.server);
    // Without a connection the message field says so.
    return state.loaded && !state.live && !state.deleted && connection?.connected === true;
  });
  const late = signal(false);
  effect(() => {
    if (!behind()) {
      late.set(false);
      return;
    }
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
