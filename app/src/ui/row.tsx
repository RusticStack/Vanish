import { Text, View, type JSX } from "nsh";
import { Button as Base } from "nsh/base";
import { cx, focusRing } from "./cx";
import { onPhone } from "./form";
import { Icon, type IconName } from "./icon";

export interface ListRowProps {
  title: string;
  subtitle?: string;
  icon?: IconName;
  /** Content before the title, instead of `icon`. */
  leading?: JSX.Element;
  /** Content at the end: a time, a badge, a button. */
  trailing?: JSX.Element;
  selected?: boolean;
  size?: "compact" | "default";
  /** Rows of the app sidebar use its own hover and selection fills. */
  surface?: "default" | "sidebar";
  accessibilityLabel?: string;
  class?: string;
  onPress?: () => void;
}

/** One line of a list. It keeps no state, so a `List` can reuse it. */
export function ListRow(props: ListRowProps) {
  const sidebar = () => props.surface === "sidebar";
  return (
    <Base
      class={cx(
        "flex-row items-center",
        onPhone() ? "min-h-12 gap-3 rounded-lg px-3 py-2 active:bg-accent" : cx("gap-2 rounded-md px-2.5", props.size === "compact" ? "min-h-7 py-0.5" : "min-h-8 py-1"),
        sidebar() ? "text-sidebar-foreground hover:bg-sidebar-hover selected:bg-sidebar-selected" : "text-foreground hover:bg-accent selected:bg-accent",
        focusRing,
        props.class,
      )}
      selected={props.selected}
      accessibilityLabel={props.accessibilityLabel ?? props.title}
      onPress={() => props.onPress?.()}
    >
      {props.leading}
      <If when={props.leading ? undefined : props.icon}>{(icon) => <Icon name={icon()} tone={sidebar() ? "sidebar-muted" : "muted"} />}</If>
      <View class="min-w-0 flex-1">
        <Text class={cx("truncate", onPhone() ? "text-base" : "text-sm")}>
          {props.title}
        </Text>
        <If when={props.subtitle}>
          {(subtitle) => (
            <Text class={cx("truncate", "text-xs", sidebar() ? "text-sidebar-muted-foreground" : "text-muted-foreground")}>
              {subtitle()}
            </Text>
          )}
        </If>
      </View>
      {props.trailing}
    </Base>
  );
}
