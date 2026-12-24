import { Switch as Base } from "nsh/base";
import { cx, focusRingApart } from "./cx";

/** An on/off setting that takes effect at once. */
export function Switch(props: {
  checked: boolean;
  accessibilityLabel: string;
  size?: "default" | "sm";
  disabled?: boolean;
  testID?: string;
  class?: string;
  onChange?: (checked: boolean) => void;
}) {
  const small = () => props.size === "sm";
  return (
    <Base
      checked={props.checked}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel}
      testID={props.testID}
      class={cx("shrink-0 rounded-full disabled:opacity-64", focusRingApart, props.class)}
      trackClass={cx(
        "flex-row items-center rounded-full bg-input p-0.5 transition-colors duration-150 checked:bg-primary",
        small() ? "h-4 w-6.5" : "h-4.5 w-7.5",
      )}
      thumbClass={cx(
        "rounded-full bg-muted-foreground transition duration-150 checked:bg-background motion-reduce:transition-none",
        small() ? "size-3 checked:translate-x-2.5" : "size-3.5 checked:translate-x-3",
      )}
      onChange={(event) => props.onChange?.(event.checked)}
    />
  );
}
