import { Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { cx, focusRing } from "./cx";
import { onPhone } from "./form";
import { Icon, type IconName, type IconTone } from "./icon";
import { tooltip } from "./tooltip";

export type BadgeVariant = "default" | "secondary" | "outline" | "destructive" | "error" | "info" | "success" | "warning";

const variants: Record<BadgeVariant, { box: string; icon: IconTone }> = {
  default: { box: "bg-primary text-primary-foreground", icon: "primary-foreground" },
  secondary: { box: "bg-secondary text-secondary-foreground", icon: "muted" },
  outline: { box: "border-input bg-input/32 text-foreground", icon: "muted" },
  destructive: { box: "bg-destructive text-white", icon: "white" },
  error: { box: "bg-destructive/16 text-destructive-foreground", icon: "destructive" },
  info: { box: "bg-info/16 text-info-foreground", icon: "info" },
  success: { box: "bg-success/16 text-success-foreground", icon: "success" },
  warning: { box: "bg-warning/16 text-warning-foreground", icon: "warning" },
};

const sizes = {
  sm: "h-4 rounded-sm px-1 text-3xs",
  default: "min-h-4.5 rounded-sm px-1 text-xs",
  lg: "min-h-5.5 rounded-sm px-1.5 text-sm",
  control: "min-h-6 rounded-lg px-2 text-xs",
};

/** A short state or count beside something. With `onPress` it is a button: say in `hint` what it does. */
export function Badge(props: {
  label: string;
  variant?: BadgeVariant;
  size?: keyof typeof sizes;
  icon?: IconName;
  class?: string;
  hint?: string;
  onPress?: () => void;
}) {
  const variant = () => variants[props.variant ?? "default"];
  const box = () =>
    cx("shrink-0 flex-row items-center justify-center gap-1 self-start border border-transparent", variant().box, sizes[props.size ?? "default"], props.class);
  const content = () => (
    <>
      <If when={props.icon}>{(icon) => <Icon name={icon()} size="xs" tone={variant().icon} />}</If>
      <Text class="font-medium truncate">{props.label}</Text>
    </>
  );
  return props.onPress ? (
    <Press
      accessibilityLabel={props.hint ?? props.label}
      tooltip={props.hint ? tooltip(props.hint) : undefined}
      class={cx(box(), "hover:opacity-80", focusRing)}
      hitSlop={onPhone() ? 12 : undefined}
      onPress={props.onPress}
    >
      {content()}
    </Press>
  ) : (
    <View class={box()}>{content()}</View>
  );
}
