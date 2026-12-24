import { Text, type JSX, type ViewRef } from "nsh";
import { Button as Base } from "nsh/base";
import { cx, focusRing, focusRingApart, press } from "./cx";
import { onPhone } from "./form";
import { Icon, type IconName, type IconTone } from "./icon";
import { Spinner } from "./spinner";
import { tooltip } from "./tooltip";

export type ButtonVariant =
  | "default"
  | "secondary"
  | "outline"
  | "ghost"
  | "ghost-muted"
  | "destructive"
  | "destructive-outline"
  | "ghost-destructive"
  | "ghost-warning"
  | "link";

export type ButtonSize =
  | "default"
  | "sm"
  | "xs"
  | "compact"
  | "micro"
  | "lg"
  | "xl"
  | "icon"
  | "icon-sm"
  | "icon-xs"
  | "icon-lg"
  | "icon-micro";

const variants: Record<ButtonVariant, { box: string; text: string; icon: IconTone }> = {
  default: { box: "border-primary bg-primary hover:bg-primary/90", text: "text-primary-foreground", icon: "primary-foreground" },
  secondary: { box: "border-transparent bg-secondary hover:bg-accent", text: "text-secondary-foreground", icon: "foreground" },
  outline: { box: "border-input bg-input/32 hover:bg-input/64", text: "text-foreground", icon: "muted" },
  ghost: { box: "border-transparent hover:bg-accent selected:bg-accent aria-expanded:bg-accent", text: "text-foreground", icon: "muted" },
  "ghost-muted": { box: "border-transparent hover:bg-accent selected:bg-accent aria-expanded:bg-accent", text: "text-muted-foreground", icon: "muted" },
  destructive: { box: "border-destructive bg-destructive hover:bg-destructive/90", text: "text-white", icon: "white" },
  "destructive-outline": { box: "border-input bg-input/32 hover:border-destructive/32 hover:bg-destructive/8", text: "text-destructive-foreground", icon: "destructive" },
  "ghost-destructive": { box: "border-transparent hover:bg-destructive/8", text: "text-destructive-foreground", icon: "destructive" },
  "ghost-warning": { box: "border-transparent hover:bg-warning/8", text: "text-warning-foreground", icon: "warning" },
  link: { box: "border-transparent", text: "text-foreground underline", icon: "muted" },
};

interface Size {
  box: string;
  text: string;
  icon: "xs" | "sm" | "md" | "lg";
  /** How far a press counts past the edges, so that small buttons are still 48 points for a finger. */
  slop?: number;
}

const compactSizes: Record<ButtonSize, Size> = {
  default: { box: "min-h-8 gap-2 rounded-lg px-2.5", text: "text-sm", icon: "md" },
  sm: { box: "min-h-7 gap-1.5 rounded-lg px-2", text: "text-sm", icon: "md" },
  xs: { box: "min-h-6 gap-1 rounded-md px-1.5", text: "text-xs", icon: "sm" },
  compact: { box: "min-h-7 gap-1.5 rounded-md px-2", text: "text-xs", icon: "sm" },
  micro: { box: "min-h-5 gap-1 rounded-sm px-1.5", text: "text-2xs", icon: "xs" },
  lg: { box: "min-h-9 gap-2 rounded-lg px-3", text: "text-sm", icon: "md" },
  xl: { box: "min-h-10 gap-2 rounded-lg px-4", text: "text-base", icon: "md" },
  icon: { box: "size-8 rounded-lg", text: "text-sm", icon: "md" },
  "icon-sm": { box: "size-7 rounded-lg", text: "text-sm", icon: "md" },
  "icon-xs": { box: "size-6 rounded-md", text: "text-xs", icon: "sm" },
  "icon-lg": { box: "size-9 rounded-lg", text: "text-sm", icon: "md" },
  "icon-micro": { box: "size-5 rounded-sm", text: "text-2xs", icon: "xs" },
};

const phoneSizes: Record<ButtonSize, Size> = {
  default: { box: "min-h-12 gap-2 rounded-xl px-4", text: "text-base", icon: "md" },
  sm: { box: "min-h-10 gap-2 rounded-lg px-3", text: "text-sm", icon: "md", slop: 4 },
  xs: { box: "min-h-9 gap-1.5 rounded-lg px-2.5", text: "text-sm", icon: "sm", slop: 6 },
  compact: { box: "min-h-9 gap-1.5 rounded-lg px-3", text: "text-sm", icon: "sm", slop: 6 },
  micro: { box: "min-h-8 gap-1 rounded-md px-2", text: "text-xs", icon: "sm", slop: 8 },
  lg: { box: "min-h-12 gap-2 rounded-xl px-5", text: "text-base", icon: "md" },
  xl: { box: "min-h-14 gap-2 rounded-xl px-6", text: "text-base", icon: "md" },
  icon: { box: "size-12 rounded-xl", text: "text-sm", icon: "lg" },
  "icon-sm": { box: "size-11 rounded-xl", text: "text-sm", icon: "lg", slop: 2 },
  "icon-xs": { box: "size-10 rounded-lg", text: "text-sm", icon: "md", slop: 4 },
  "icon-lg": { box: "size-12 rounded-xl", text: "text-sm", icon: "lg" },
  "icon-micro": { box: "size-8 rounded-md", text: "text-xs", icon: "sm", slop: 8 },
};

const sizes = onPhone() ? phoneSizes : compactSizes;

export interface ButtonProps {
  /** The text. Leave out for an icon button and give `accessibilityLabel`. */
  label?: string;
  icon?: IconName;
  trailingIcon?: IconName;
  /** Content instead of `label` (a status dot, two lines). */
  children?: JSX.Element;
  variant?: ButtonVariant;
  size?: ButtonSize;
  disabled?: boolean;
  /** Shows a spinner in place of the icon and takes no press. */
  loading?: boolean;
  /** A toggled button or the current choice. */
  selected?: boolean;
  /** For a button that opens something. */
  expanded?: boolean;
  accessibilityLabel?: string;
  /** Hover text; `keys` is shown beside it. */
  hint?: string;
  keys?: string;
  testID?: string;
  /** Layout only: margins, width, alignment. */
  class?: string;
  ref?: (view: ViewRef) => void;
  onPress?: () => void;
}

export function Button(props: ButtonProps) {
  const variant = () => variants[props.variant ?? "default"];
  const size = () => sizes[props.size ?? "default"];
  return (
    <Base
      ref={(view: ViewRef) => props.ref?.(view)}
      class={cx(
        "shrink-0 flex-row items-center justify-center border disabled:opacity-64",
        press,
        (props.variant ?? "default") === "default" ? focusRingApart : focusRing,
        variant().box,
        variant().text,
        size().box,
        props.class,
      )}
      disabled={props.disabled || props.loading}
      busy={props.loading}
      selected={props.selected}
      expanded={props.expanded ?? null}
      accessibilityLabel={props.accessibilityLabel ?? props.label ?? props.hint ?? null}
      tooltip={props.hint ? tooltip(props.hint, props.keys) : undefined}
      testID={props.testID}
      hitSlop={size().slop}
      onPress={() => props.onPress?.()}
    >
      <If when={props.loading}>
        <Spinner size={size().icon} tone={variant().icon} />
      </If>
      <If when={props.loading ? undefined : props.icon}>{(icon) => <Icon name={icon()} size={size().icon} tone={variant().icon} />}</If>
      <If when={props.label && !props.children} else={props.children}>
        <Text class={cx("truncate", "font-medium", size().text)}>
          {props.label}
        </Text>
      </If>
      <If when={props.trailingIcon}>{(trailingIcon) => <Icon name={trailingIcon()} size="sm" tone={variant().icon} />}</If>
    </Base>
  );
}
