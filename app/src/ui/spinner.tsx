import { View } from "nsh";
import { cx } from "./cx";
import { Icon, type IconSize, type IconTone } from "./icon";

/** Work in progress. It turns only while shown, and stands still under reduced motion. */
export function Spinner(props: { size?: IconSize; tone?: IconTone; label?: string; class?: string }) {
  return (
    <View
      class={cx("animate-spin motion-reduce:animate-none", props.class)}
      accessible
      role="progressbar"
      accessibilityLabel={props.label ?? "Loading"}
    >
      <Icon name="loader-circle" size={props.size} tone={props.tone ?? "foreground"} />
    </View>
  );
}
