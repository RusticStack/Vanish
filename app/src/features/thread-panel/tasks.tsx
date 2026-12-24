// The list of tasks the agent keeps for itself. Folded it shows the one it is at.
import { Scroll, signal, Text, View } from "nsh";
import { Button, cx, focusRing, Icon, type IconName, type IconTone } from "../../ui";
import type { PanelTask } from "./data";

const looks: Record<PanelTask["progress"], { word: string; icon: IconName; tone: IconTone; ink: string }> = {
  pending: { word: "Pending", icon: "circle", tone: "muted", ink: "text-muted-foreground" },
  running: { word: "Running", icon: "circle-dot", tone: "primary", ink: "text-foreground" },
  done: { word: "Completed", icon: "check", tone: "success", ink: "text-muted-foreground" },
};

/** "12s", "4m 9s", "1h 5m". */
function lasted(ms: number) {
  const seconds = Math.max(1, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return seconds % 60 ? `${minutes}m ${seconds % 60}s` : `${minutes}m`;
  return minutes % 60 ? `${Math.floor(minutes / 60)}h ${minutes % 60}m` : `${Math.floor(minutes / 60)}h`;
}

function Line(props: { task: PanelTask }) {
  const look = () => looks[props.task.progress];
  return (
    <View class="flex-row items-start gap-2 px-2 py-1" accessible accessibilityLabel={`${look().word}: ${props.task.text}`}>
      <View class="h-4 justify-center">
        <Icon name={look().icon} tone={look().tone} size="sm" />
      </View>
      <Text class={cx("min-w-0 flex-1 text-xs", look().ink)}>{props.task.text}</Text>
      <If when={props.task.took}>{(took) => <Text class="shrink-0 text-2xs tabular-nums text-muted-foreground">{lasted(took())}</Text>}</If>
    </View>
  );
}

export function Tasks(props: { tasks: readonly PanelTask[] }) {
  const open = signal(false);
  const done = () => props.tasks.filter((task) => task.progress === "done").length;
  const current = () => props.tasks.find((task) => task.progress === "running") ?? props.tasks.find((task) => task.progress === "pending");
  const shown = () => (open() ? props.tasks : [current() ?? []].flat());
  return (
    <>
      <View class="min-h-7 flex-row items-center pl-2">
        <Text class="min-w-0 flex-1 text-xs font-medium text-muted-foreground" role="header">Tasks</Text>
        <Button
          size="xs"
          variant="ghost-muted"
          label={`${done()}/${props.tasks.length}`}
          icon={open() ? "chevron-down" : "chevron-right"}
          accessibilityLabel={`${open() ? "Collapse" : "Expand"} tasks, ${done()} of ${props.tasks.length} completed`}
          onPress={() => open.update((is) => !is)}
        />
      </View>
      <Scroll class={cx("max-h-48 rounded-md", focusRing)} accessibilityLabel="Agent tasks">
        <Each of={shown()} key={(task) => task.id}>{(task) => <Line task={task()} />}</Each>
        <If when={shown().length === 0}>
          <Text class="px-2 py-1 text-xs text-muted-foreground">All done</Text>
        </If>
      </Scroll>
    </>
  );
}
