// The state of a thread in the place of its time: icon, word and, while it works, how long.
import { cleanup, effect, Image, signal, Text, View } from "nsh";
import { cx, type IconName } from "../../ui";
import { icons } from "../../ui/icons";
import { lasting, MINUTE, useClock } from "./clock";
import type { RowStatus } from "./data";

interface Look {
  label: string;
  icon: IconName;
  text: string;
  tint: string;
}

const muted = { text: "text-sidebar-muted-foreground", tint: "tint-sidebar-muted-foreground" };
const info = { text: "text-info-foreground", tint: "tint-info-foreground" };
const warning = { text: "text-warning-foreground", tint: "tint-warning-foreground" };
const question = { text: "text-indigo-300", tint: "tint-indigo-300" };

const statusLooks: Record<Exclude<RowStatus, "none">, Look> = {
  connecting: { label: "Connecting", icon: "unplug", ...muted },
  reconnecting: { label: "Reconnecting", icon: "unplug", ...muted },
  offline: { label: "Offline", icon: "unplug", ...muted },
  preparing: { label: "Setting up", icon: "circle-dashed", ...info },
  working: { label: "Working", icon: "circle-dashed", ...info },
  goal: { label: "Goal", icon: "circle-dashed", ...info },
  waiting: { label: "Waiting", icon: "circle-dot-dashed", ...muted },
  approval: { label: "Approval", icon: "shield-alert-filled", ...warning },
  input: { label: "Input", icon: "circle-help-filled", ...question },
  action: { label: "Needs you", icon: "user-alert-filled", ...question },
  limited: { label: "Limited", icon: "hourglass", ...warning },
  failed: { label: "Failed", icon: "circle-alert-filled", text: "text-destructive-foreground", tint: "tint-destructive-foreground" },
  woke: { label: "Woke", icon: "alarm-clock-filled", ...info },
  done: { label: "Done", icon: "circle-check-filled", text: "text-success-foreground", tint: "tint-success-foreground" },
};

const lasts = new Set<RowStatus>(["working", "goal", "waiting"]);

function LastingSeconds(props: { since: number }) {
  const now = useClock(1000);
  return <Text class="text-xs tabular-nums">{lasting(props.since, now())}</Text>;
}

/** Ticks every second only while seconds are shown; past a minute it shares the minute clock. */
function Lasting(props: { since: number }) {
  const minute = useClock(MINUTE);
  const underMinute = signal(Date.now() - props.since < MINUTE);
  effect(() => {
    const left = MINUTE - Math.max(0, Date.now() - props.since);
    if (left <= 0) return underMinute.set(false);
    underMinute.set(true);
    const timer = setTimeout(() => underMinute.set(false), left);
    cleanup(() => clearTimeout(timer));
  });
  return (
    <If when={underMinute()} else={<Text class="text-xs tabular-nums">{lasting(props.since, Math.max(minute(), props.since + MINUTE))}</Text>}>
      <LastingSeconds since={props.since} />
    </If>
  );
}

/** Draws nothing for a thread without a state to tell. */
export function StatusMark(props: { status: RowStatus; since?: number | null; iconOnly?: boolean }) {
  const look = () => (props.status === "none" ? null : statusLooks[props.status]);
  return (
    <If when={look()}>
      {(shown) => (
        <View class={cx("shrink-0 flex-row items-center gap-1", shown().text)}>
          <Image src={icons[shown().icon]} class={cx("size-3.5 shrink-0", shown().tint)} accessibilityElementsHidden />
          {props.iconOnly ? null : <Text class="text-xs font-medium">{shown().label}</Text>}
          <If when={!props.iconOnly && lasts.has(props.status) ? props.since : null}>{(since) => <Lasting since={since()} />}</If>
        </View>
      )}
    </If>
  );
}

/** The state before a name. At rest a small dot keeps the names below each other. */
export function StatusSlot(props: { status: RowStatus }) {
  return (
    <View class="w-3.5 shrink-0 items-center justify-center">
      <If when={props.status !== "none"} else={<View class="size-1.5 rounded-full bg-sidebar-label/60" />}>
        <StatusMark status={props.status} iconOnly />
      </If>
    </View>
  );
}

/** What a screen reader says after a thread's title. */
export const statusWords = (status: RowStatus) => (status === "none" ? "" : statusLooks[status].label);
