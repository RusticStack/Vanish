import { Text, View, type JSX, type ViewRef } from "nsh";
import { Button as Base } from "nsh/base";
import { cx, focusRing } from "./cx";
import { onPhone } from "./form";
import { Icon, type IconName } from "./icon";
import { tooltip } from "./tooltip";

const cell = cx("flex-row items-center rounded-md hover:bg-accent aria-expanded:bg-accent disabled:opacity-64", onPhone() ? "min-h-12 gap-3 active:bg-accent" : "min-h-8 gap-2");

/** A row of the card over a chat: what it is about, and what it says. */
export function PanelRow(props: {
  icon?: IconName;
  /** Instead of `icon`. */
  leading?: JSX.Element;
  label: string;
  /** Muted, after the label. */
  detail?: string;
  trailing?: JSX.Element;
  accessibilityLabel?: string;
  /** For a row that opens something. */
  expanded?: boolean;
  disabled?: boolean;
  /** Why it is disabled. */
  reason?: string | null;
  hint?: string;
  muted?: boolean;
  testID?: string;
  class?: string;
  ref?: (view: ViewRef) => void;
  onPress?: () => void;
}): JSX.Element {
  const hint = () => (props.disabled && props.reason) || props.hint;
  return (
    <Base
      ref={(view: ViewRef) => props.ref?.(view)}
      class={cx(cell, "min-w-0 px-2", focusRing, props.class)}
      disabled={props.disabled}
      expanded={props.expanded ?? null}
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      accessibilityDescription={(props.disabled && props.reason) || undefined}
      tooltip={hint() ? tooltip(hint()!, undefined, "left") : undefined}
      testID={props.testID}
      onPress={() => props.onPress?.()}
    >
      {props.leading ?? (props.icon ? <Icon name={props.icon} size="sm" /> : null)}
      <Text class={cx("min-w-0 truncate", onPhone() ? "text-base" : "text-sm", !props.detail && "flex-1", props.muted ? "text-muted-foreground" : "font-medium text-foreground")}>{props.label}</Text>
      <If when={props.detail}>{(detail) => <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{detail()}</Text>}</If>
      {props.trailing}
    </Base>
  );
}

/** The narrow half at the end of a row that opens the other choices. */
export function PanelChevron(props: { label: string; disabled?: boolean; testID?: string }): JSX.Element {
  return (
    <Base class={cx(cell, "shrink-0", onPhone() ? "px-4" : "px-1.5", focusRing)} disabled={props.disabled} accessibilityLabel={props.label} accessibilityState={{ hasPopup: true }} tooltip={tooltip(props.label, undefined, "left")} testID={props.testID}>
      <Icon name="chevron-down" size="xs" />
    </Base>
  );
}

/** What cannot be pressed in that card: the same line without a hover. */
export function PanelText(props: { icon: IconName; label: string; hint?: string; accessibilityLabel?: string }): JSX.Element {
  return (
    <View class={cx("flex-row items-center px-2", onPhone() ? "min-h-12 gap-3" : "min-h-8 gap-2")} accessible accessibilityLabel={props.accessibilityLabel ?? props.label} tooltip={props.hint ? tooltip(props.hint, undefined, "left") : undefined}>
      <Icon name={props.icon} size="sm" />
      <Text class="min-w-0 flex-1 truncate text-sm text-muted-foreground">{props.label}</Text>
    </View>
  );
}
