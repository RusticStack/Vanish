// Processors, memory and disk of the computer the chat runs on.
import { Text, untracked, View } from "nsh";
import { cx, focusRing, tooltip } from "../../ui";
import { followLoad, type LoadRow } from "./data";
import { bars, ink } from "./usage";

function Row(props: { row: LoadRow }) {
  return (
    <View
      class={cx("min-h-6 flex-row items-center gap-3 rounded-md px-2 hover:bg-accent", focusRing)}
      focusable
      accessible
      accessibilityLabel={`${props.row.label}: ${props.row.value}. ${props.row.hint.join(". ")}`}
      tooltip={tooltip(props.row.hint.join("\n"), undefined, "left")}
    >
      <Text class="w-14 shrink-0 text-xs text-muted-foreground">{props.row.label}</Text>
      <View class={cx("h-0.75 min-w-6 flex-1 rounded-full bg-muted-foreground/24", props.row.used == null && "opacity-0")}>
        <View class={cx("h-full rounded-full", props.row.tone ? bars[props.row.tone] : "bg-muted-foreground")} style={{ width: `${props.row.used ?? 0}%` }} />
      </View>
      <Text class={cx("shrink-0 text-xs tabular-nums", props.row.tone ? ink(props.row.tone) : "text-muted-foreground")}>{props.row.value}</Text>
    </View>
  );
}

export function MachineLoadRows(props: { server: string }) {
  const rows = followLoad(untracked(() => props.server));
  return (
    <If when={rows().length > 0}>
      <View role="group" accessibilityLabel="Machine load">
        <Each of={rows()} key={(row) => row.label}>{(row) => <Row row={row()} />}</Each>
      </View>
    </If>
  );
}
