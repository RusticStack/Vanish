import { View } from "nsh";
import { cx } from "./cx";

/** The shape of content still loading. It does not pulse. */
export function Skeleton(props: { shape?: "block" | "card" | "pill"; class?: string }) {
  const shape = () => ({ block: "rounded-sm", card: "rounded-lg", pill: "rounded-full" })[props.shape ?? "block"];
  return <View class={cx("bg-muted-foreground/15", shape(), props.class ?? "h-4 w-full")} accessibilityElementsHidden />;
}
