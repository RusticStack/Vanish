import { Text, View, type JSX } from "nsh";
import { cx } from "./cx";

/** A titled box of settings rows. */
export function SettingsGroup(props: { title?: string; description?: string; actions?: JSX.Element; children: JSX.Element; class?: string }) {
  return (
    <View class={cx("gap-2", props.class)}>
      {props.title ? (
        <View class="flex-row items-end gap-3 px-1">
          <View class="min-w-0 flex-1 gap-0.5">
            <Text class="text-sm font-semibold text-foreground" role="header">
              {props.title}
            </Text>
            {props.description ? <Text class="text-xs text-muted-foreground">{props.description}</Text> : null}
          </View>
          {props.actions}
        </View>
      ) : null}
      <View class="overflow-hidden rounded-2xl border border-border bg-card">{props.children}</View>
    </View>
  );
}

/** One setting: its name and explanation left, its control right. */
export function SettingsRow(props: {
  title: string;
  description?: string;
  /** The control. */
  children?: JSX.Element;
  /** Content under the row, the width of the group. */
  below?: JSX.Element;
  class?: string;
}) {
  return (
    <View class={cx("gap-3 border-t border-border px-4 py-3 first:border-t-0", props.class)}>
      {/* A wide control moves under the text where the row is narrow. */}
      <View class="flex-row flex-wrap items-center gap-x-4 gap-y-2">
        <View class="min-w-40 flex-1 gap-0.5">
          <Text class="text-sm font-medium text-foreground">{props.title}</Text>
          {props.description ? <Text class="text-xs text-muted-foreground">{props.description}</Text> : null}
        </View>
        {props.children}
      </View>
      {props.below}
    </View>
  );
}
