// A line of a project menu that is not a project.
import { Text, View } from "nsh";
import { cx, focusRing, Icon, type IconName, phone } from "../../ui";

export function Choice(props: { icon: IconName; label: string; chosen?: boolean; onPress: () => void }) {
  return (
    <View
      class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
      role="menuitem"
      focusable
      accessible
      accessibilityLabel={props.label}
      accessibilityState={{ checked: props.chosen }}
      onPress={() => props.onPress()}
    >
      <Icon name={props.icon} size="md" />
      <Text class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{props.label}</Text>
      <If when={props.chosen}><Icon name="check" size="sm" tone="foreground" /></If>
    </View>
  );
}
