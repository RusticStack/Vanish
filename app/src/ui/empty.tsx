import { Text, View, type JSX } from "nsh";
import { cx } from "./cx";
import { Icon, type IconName } from "./icon";

/** What an area says when it has nothing to show, and what to do about it. */
export function EmptyState(props: { title: string; description?: string; icon?: IconName; actions?: JSX.Element; class?: string }) {
  return (
    <View class={cx("flex-1 items-center justify-center gap-3 p-6", props.class)}>
      {props.icon ? (
        <View class="size-10 items-center justify-center rounded-xl border border-border bg-card">
          <Icon name={props.icon} size="lg" />
        </View>
      ) : null}
      <View class="max-w-90 items-center gap-1">
        <Text class="text-center text-base font-medium text-foreground" role="header">
          {props.title}
        </Text>
        {props.description ? <Text class="text-center text-sm text-muted-foreground">{props.description}</Text> : null}
      </View>
      {props.actions ? <View class="flex-row gap-2">{props.actions}</View> : null}
    </View>
  );
}
