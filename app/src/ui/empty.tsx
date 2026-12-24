import { Text, View, type JSX } from "nsh";
import { cx } from "./cx";
import { Icon, type IconName } from "./icon";

/** What an area says when it has nothing to show, and what to do about it. */
export function EmptyState(props: { title: string; description?: string; icon?: IconName; actions?: JSX.Element; class?: string }) {
  return (
    <View class={cx("flex-1 items-center justify-center gap-3 p-6", props.class)}>
      <If when={props.icon}>
        {(icon) => (
          <View class="size-10 items-center justify-center rounded-xl border border-border bg-card">
            <Icon name={icon()} size="lg" />
          </View>
        )}
      </If>
      <View class="max-w-90 items-center gap-1">
        <Text class="text-center text-base font-medium text-foreground" role="header">
          {props.title}
        </Text>
        <If when={props.description}>{(description) => <Text class="text-center text-sm text-muted-foreground">{description()}</Text>}</If>
      </View>
      <If when={props.actions}>
        {(actions) => <View class="flex-row gap-2">{actions()}</View>}
      </If>
    </View>
  );
}
