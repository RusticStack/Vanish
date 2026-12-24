// A row that does the usual thing, with a chevron for the others.
import { Text, View, type JSX } from "nsh";
import { cx, focusRing, Icon, type IconName, Menu, type MenuEntry, onPhone } from "../../ui";

const cell = cx("flex-row items-center gap-2 rounded-md px-2 hover:bg-accent disabled:opacity-64", onPhone() ? "min-h-12" : "min-h-8");

export function SplitRow(props: {
  icon?: IconName;
  /** A picture in the icon's place. */
  mark?: JSX.Element;
  label: string;
  accessibilityLabel?: string;
  disabled?: boolean;
  choose: string;
  items: readonly MenuEntry[];
  onPress: () => void;
}): JSX.Element {
  return (
    <View class="flex-row items-center gap-0.5">
      <View
        class={cx(cell, "min-w-0 flex-1", focusRing)}
        role="button"
        focusable
        accessible
        disabled={props.disabled}
        accessibilityLabel={props.accessibilityLabel ?? props.label}
        onPress={() => props.onPress()}
      >
        {props.mark}
        <If when={props.icon}>{(icon) => <Icon name={icon()} size="sm" />}</If>
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{props.label}</Text>
      </View>
      <Menu
        align="end"
        items={props.items}
        trigger={
          <View class={cx(cell, "px-1.5", focusRing)} role="button" focusable accessible accessibilityLabel={props.choose} accessibilityState={{ hasPopup: true }}>
            <Icon name="chevron-down" size="xs" />
          </View>
        }
      />
    </View>
  );
}
