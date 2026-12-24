// The section Automations of the thread panel: the scheduled tasks whose runs go to the chat.
import { signal, Text, View } from "nsh";
import { chatKey, type ChatRef } from "../../shell/api";
import { editSchedule, openSchedules, runSchedule, schedules, setSchedulePaused, type TaskRow } from "../../shell/schedules";
import { timeUntil, useClock } from "../../shell/time";
import { Button, cx, Icon, Switch, tooltip } from "../../ui";

const MINUTE = 60_000;
const dots: Record<TaskRow["run"], string> = { never: "bg-muted-foreground", running: "bg-info", queued: "bg-warning", succeeded: "bg-success", failed: "bg-destructive" };

function Task(props: { server: string; task: TaskRow }) {
  const now = useClock(MINUTE);
  const busy = signal(false);
  const blocked = () => (props.task.run === "failed" ? null : props.task.error);
  const when = () => {
    const { schedule, enabled, next } = props.task;
    const then = blocked() ?? (!enabled ? "paused" : next == null ? null : `next ${timeUntil(next, now())}`);
    return [schedule, then].filter(Boolean).join(" · ");
  };
  const change = async (work: Promise<unknown>) => {
    busy.set(true);
    await work;
    busy.set(false);
  };
  return (
    <View class="min-h-10 flex-row items-center gap-1 pl-2">
      <View class="mr-1 size-4 shrink-0 items-center justify-center">
        <Icon name="calendar-clock" size="sm" />
        <View class={cx("absolute -right-1 -top-1 size-1.5 rounded-full", dots[props.task.run])} />
      </View>
      <View class="min-w-0 flex-1" tooltip={tooltip(`${props.task.title}\n${when()}`)}>
        <Text class="truncate text-sm font-medium text-foreground">{props.task.title}</Text>
        <Text class="truncate text-2xs text-muted-foreground">{when()}</Text>
      </View>
      <Button size="icon-xs" variant="ghost-muted" icon="pencil" hint="Edit automation" accessibilityLabel={`Edit ${props.task.title}`} onPress={() => editSchedule(props.server, props.task.id)} />
      <If when={!props.task.webhook}>
        <Button
          size="icon-xs"
          variant="ghost-muted"
          icon="play"
          hint="Run now"
          accessibilityLabel={`Run ${props.task.title} now`}
          disabled={busy() || props.task.run === "running"}
          onPress={() => void change(runSchedule(props.server, props.task.id))}
        />
      </If>
      <Switch
        size="sm"
        checked={props.task.enabled}
        disabled={busy()}
        accessibilityLabel={`${props.task.enabled ? "Pause" : "Resume"} ${props.task.title}`}
        onChange={(on) => void change(setSchedulePaused(props.server, props.task.id, !on))}
      />
    </View>
  );
}

export function Automations(props: { chat: ChatRef }) {
  const list = schedules(() => props.chat.server);
  const mine = () => (list()?.tasks ?? []).filter((task) => task.chat?.thread === props.chat.thread);
  const error = () => list()?.error;
  return (
    <If when={mine().length > 0 || error()}>
      <View class="-mx-2 my-1 h-px bg-border" />
      <View class="min-h-7 flex-row items-center pl-2">
        <Text class="min-w-0 flex-1 text-xs font-medium text-muted-foreground" role="header">Automations</Text>
        <Button size="icon-xs" variant="ghost-muted" icon="sliders-horizontal" hint="Manage scheduled tasks" onPress={() => openSchedules(props.chat.server)} />
      </View>
      <Each of={mine()} key={(task) => `${chatKey(props.chat)}/${task.id}`}>{(task) => <Task server={props.chat.server} task={task()} />}</Each>
      <If when={error()}>{(text) => <Text class="px-2 py-1 text-2xs text-destructive-foreground">{`Could not load automations: ${text()}`}</Text>}</If>
    </If>
  );
}
