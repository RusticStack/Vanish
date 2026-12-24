import { keymap, Text, View } from "nsh";
import { cx } from "./cx";
import { onPhone } from "./form";

/**
 * A key or keystroke: `keys="mod+k"` shows one cap per key with the platform's
 * names, `label` shows text as given.
 */
export function Kbd(props: { keys?: string; label?: string; variant?: "default" | "outline" | "on-primary"; class?: string }) {
  // A phone has no keys to press.
  if (onPhone()) return null;
  const caps = () => (props.label !== undefined ? [props.label] : props.keys ? keymap.label(props.keys).split(/\+(?=.)/) : []);
  return (
    <View class={cx("shrink-0 flex-row items-center gap-1", props.class)}>
      <Each of={caps()} key={(cap) => cap}>
        {(cap) => (
          <View
            class={cx(
              "h-5 min-w-5 flex-row items-center justify-center rounded px-1",
              props.variant === "outline" ? "border border-b-2 border-foreground/15" : props.variant === "on-primary" ? "bg-primary-foreground/16" : "bg-foreground/7",
            )}
          >
            <Text class={cx("text-xs font-medium truncate", props.variant === "on-primary" ? "text-primary-foreground" : "text-muted-foreground")}>
              {cap()}
            </Text>
          </View>
        )}
      </Each>
    </View>
  );
}
