import { Text, View, type JSX } from "nsh";
import { cx } from "./cx";

/** The heading of a group of rows. `accessory` replaces the rule line. */
export function SectionHeader(props: { label: string; accessory?: JSX.Element }) {
  return (
    <View class="min-h-8 flex-row items-center px-2" role="header">
      <View class="min-w-0 flex-1 flex-row items-center gap-2">
        <Text class="truncate text-xs font-medium text-muted-foreground">
          {props.label}
        </Text>
        <View class={cx("flex-1", !props.accessory && "h-px bg-border")} />
        {props.accessory}
      </View>
    </View>
  );
}
