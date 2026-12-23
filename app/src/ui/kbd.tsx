import { keymap, Text, View } from "nsh";
import { cx } from "./cx";

/**
 * A key or keystroke: `keys="mod+k"` shows one cap per key with the platform's
 * names, `label` shows text as given.
 */
export function Kbd(props: { keys?: string; label?: string; variant?: "default" | "outline"; class?: string }) {
  const caps = () => (props.label !== undefined ? [props.label] : props.keys ? keymap.label(props.keys).split(/\+(?=.)/) : []);
  return (
    <View class={cx("shrink-0 flex-row items-center gap-1", props.class)}>
      <Each of={caps()} key={(cap) => cap}>
        {(cap) => (
          <View
            class={cx(
              "h-5 min-w-5 flex-row items-center justify-center rounded px-1",
              props.variant === "outline" ? "border border-b-2 border-foreground/15" : "bg-foreground/7",
            )}
          >
            <Text class="text-xs font-medium text-muted-foreground truncate">
              {cap()}
            </Text>
          </View>
        )}
      </Each>
    </View>
  );
}
