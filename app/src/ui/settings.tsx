import { Text, View, type JSX, type ViewRef } from "nsh";
import { cx } from "./cx";
import { onPhone, phone } from "./form";

/** A titled box of settings rows. */
export function SettingsGroup(props: { title?: string; description?: string; actions?: JSX.Element; children: JSX.Element; class?: string }) {
  return (
    <View class={cx("gap-3", props.class)}>
      <If when={props.title}>
        <View class="flex-row items-end gap-3 px-4">
          <View class="min-w-0 flex-1 gap-0.5">
            <Text class="text-base font-semibold text-foreground" role="header">
              {props.title}
            </Text>
            <If when={props.description}><Text class="text-xs text-muted-foreground">{props.description}</Text></If>
          </View>
          {props.actions}
        </View>
      </If>
      <View class="overflow-hidden rounded-2xl border border-border bg-card">{props.children}</View>
    </View>
  );
}

/** One setting: its name and explanation left, its control right, or under them in a narrow window. */
export function SettingsRow(props: {
  title: string;
  description?: string;
  /** Beside the title: a reset button, where the value comes from. */
  mark?: JSX.Element;
  /** Under the description: why it is not saved, what is missing. */
  note?: JSX.Element;
  /** The control. */
  children?: JSX.Element;
  /** Content under the row, the width of the group. */
  below?: JSX.Element;
  /** Points the row out, after a search led to it. */
  highlighted?: boolean;
  class?: string;
  ref?: (node: ViewRef) => void;
}) {
  return (
    <View
      ref={props.ref}
      class={cx(
        "gap-3 border-t border-border px-4 py-3 first:border-t-0 transition-colors duration-300 motion-reduce:transition-none",
        phone("min-h-14 justify-center"),
        props.highlighted && "bg-primary/16",
        props.class,
      )}
    >
      {/* A wide control moves under the text where the row is narrow. */}
      <View class="flex-row flex-wrap items-center gap-x-4 gap-y-2">
        <View class="min-w-40 flex-1 gap-0.5">
          <View class="min-h-6 flex-row items-center gap-1.5">
            <Text class={cx("min-w-0 shrink font-medium text-foreground", onPhone() ? "text-base" : "text-sm")}>{props.title}</Text>
            {props.mark}
          </View>
          <If when={props.description}><Text class={cx("text-muted-foreground", onPhone() ? "text-sm" : "text-xs")}>{props.description}</Text></If>
          {props.note}
        </View>
        {props.children}
      </View>
      {props.below}
    </View>
  );
}
