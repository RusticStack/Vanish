import { Text, View, type JSX } from "nsh";
import { Button as Base } from "nsh/base";
import { cx, focusRing } from "./cx";
import { onPhone } from "./form";
import { Icon } from "./icon";

const tones = { muted: "text-muted-foreground", emphasized: "text-foreground", accent: "text-primary" };

/**
 * The heading of a group of rows. With `open` given it folds: the whole line is
 * the button. `accessory` replaces the rule line.
 */
export function SectionHeader(props: {
  label: string;
  open?: boolean;
  tone?: keyof typeof tones;
  accessory?: JSX.Element;
  class?: string;
  onToggle?: () => void;
}) {
  const folds = () => props.open !== undefined;
  const content = () => (
    <View class="min-w-0 flex-1 flex-row items-center gap-2">
      <Text class={cx("truncate", "text-xs font-medium", tones[props.tone ?? "muted"])}>
        {props.label}
      </Text>
      <View class={cx("flex-1", !props.accessory && "h-px bg-border")} />
      {props.accessory}
      <If when={folds()}>
        <Icon name={props.open ? "chevron-down" : "chevron-right"} size="xs" />
      </If>
    </View>
  );
  return (
    <If
      when={folds()}
      else={
        <View class={cx("min-h-8 flex-row items-center px-2", props.class)} role="header">
          {content()}
        </View>
      }
    >
      <Base
        class={cx("flex-row items-center rounded-md px-2 hover:bg-accent", onPhone() ? "min-h-12 active:bg-accent" : "min-h-8", focusRing, props.class)}
        expanded={props.open ?? null}
        accessibilityLabel={props.label}
        onPress={() => props.onToggle?.()}
      >
        {content()}
      </Base>
    </If>
  );
}
