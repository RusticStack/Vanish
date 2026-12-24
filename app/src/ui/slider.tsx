import { Slider as Base } from "nsh/base";
import { cx } from "./cx";
import { onPhone } from "./form";

export function Slider(props: {
  value: number;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  accessibilityLabel: string;
  class?: string;
  onChange?: (value: number) => void;
  onChangeEnd?: (value: number) => void;
}) {
  return (
    <Base
      value={props.value}
      min={props.min}
      max={props.max}
      step={props.step}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel}
      class={cx("justify-center disabled:opacity-64", onPhone() ? "h-12" : "h-5", props.class)}
      trackClass={cx("w-full justify-center", onPhone() ? "h-12" : "h-5")}
      indicatorClass="h-1 w-full rounded-full bg-input"
      rangeClass="h-1 rounded-full bg-primary"
      thumbClass={cx(onPhone() ? "size-6" : "size-4", "rounded-full border border-input bg-white focus-visible:ring-2 focus-visible:ring-ring")}
      onChange={(event) => {
        if (typeof event.value === "number") props.onChange?.(event.value);
      }}
      onChangeEnd={(event) => {
        if (typeof event.value === "number") props.onChangeEnd?.(event.value);
      }}
    />
  );
}
