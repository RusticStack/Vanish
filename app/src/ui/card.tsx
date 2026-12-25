import { Text, View, type JSX } from "nsh";
import { cx } from "./cx";

/** A raised block of related things. */
export function Card(props: { title?: string; footer?: JSX.Element; children?: JSX.Element; class?: string }) {
  return (
    <View class={cx("rounded-2xl border border-border bg-card text-card-foreground", props.class)}>
      <If when={props.title}>
        {(title) => (
          <Text class="px-4 pt-4 text-sm font-semibold text-card-foreground" role="header">
            {title()}
          </Text>
        )}
      </If>
      <If when={props.children}>
        {(children) => <View class="p-4">{children()}</View>}
      </If>
      <If when={props.footer}>
        {(footer) => <View class="flex-row justify-end gap-2 border-t border-border px-4 py-3">{footer()}</View>}
      </If>
    </View>
  );
}
