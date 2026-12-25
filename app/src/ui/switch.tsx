import { Switch as Base } from "nsh/base";
import { cx, focusRingApart } from "./cx";
import { onPhone } from "./form";

const parts = onPhone()
  ? { track: "h-8 w-13 p-1", thumb: "size-6 checked:translate-x-5" }
  : { track: "h-4.5 w-7.5 p-0.5", thumb: "size-3.5 checked:translate-x-3" };
const smallParts = onPhone() ? parts : { track: "h-4 w-6.5 p-0.5", thumb: "size-3 checked:translate-x-2.5" };

/** An on/off setting that takes effect at once. */
export function Switch(props: {
  checked: boolean;
  accessibilityLabel: string;
  size?: "default" | "sm";
  disabled?: boolean;
  onChange?: (checked: boolean) => void;
}) {
  const part = () => (props.size === "sm" ? smallParts : parts);
  return (
    <Base
      checked={props.checked}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel}
      hitSlop={onPhone() ? 8 : undefined}
      class={cx("shrink-0 rounded-full disabled:opacity-64", focusRingApart)}
      trackClass={cx(
        "flex-row items-center rounded-full bg-input transition-colors duration-150 checked:bg-primary",
        part().track,
      )}
      thumbClass={cx(
        "rounded-full bg-muted-foreground transition duration-150 checked:bg-background motion-reduce:transition-none",
        part().thumb,
      )}
      onChange={(event) => props.onChange?.(event.checked)}
    />
  );
}
