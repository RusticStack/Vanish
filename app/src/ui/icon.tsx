import { Image } from "nsh";
import { cx } from "./cx";
import { onPhone } from "./form";
import { icons, type IconName } from "./icons";

export type { IconName };

export type IconTone =
  | "muted"
  | "foreground"
  | "primary"
  | "primary-foreground"
  | "white"
  | "destructive"
  | "warning"
  | "success"
  | "info"
  | "sidebar"
  | "sidebar-muted";

const tones: Record<IconTone, string> = {
  muted: "tint-muted-foreground",
  foreground: "tint-foreground",
  primary: "tint-primary",
  "primary-foreground": "tint-primary-foreground",
  white: "tint-white",
  destructive: "tint-destructive-foreground",
  warning: "tint-warning-foreground",
  success: "tint-success-foreground",
  info: "tint-info-foreground",
  sidebar: "tint-sidebar-foreground",
  "sidebar-muted": "tint-sidebar-muted-foreground",
};

export type IconSize = "xs" | "sm" | "md" | "lg" | "xl";

const sizes: Record<IconSize, string> = onPhone()
  ? { xs: "size-3.5", sm: "size-4", md: "size-4.5", lg: "size-5.5", xl: "size-7" }
  : { xs: "size-3", sm: "size-3.5", md: "size-4", lg: "size-5", xl: "size-6" };

/** One lucide glyph. Decoration: name the control around it, not the icon. */
export function Icon(props: { name: IconName; size?: IconSize; tone?: IconTone; class?: string }) {
  return (
    <Image
      src={icons[props.name]}
      class={cx("shrink-0", sizes[props.size ?? "md"], tones[props.tone ?? "muted"], props.class)}
      accessibilityElementsHidden
    />
  );
}
