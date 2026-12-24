import { Slider as Base } from "nsh/base";
import { cx } from "./cx";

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
      class={cx("h-5 justify-center disabled:opacity-64", props.class)}
      trackClass="h-5 w-full justify-center"
      indicatorClass="h-1 w-full rounded-full bg-input"
      rangeClass="h-1 rounded-full bg-primary"
      thumbClass="size-4 rounded-full border border-input bg-white focus-visible:ring-2 focus-visible:ring-ring"
      onChange={(event) => {
        if (typeof event.value === "number") props.onChange?.(event.value);
      }}
      onChangeEnd={(event) => {
        if (typeof event.value === "number") props.onChangeEnd?.(event.value);
      }}
    />
  );
}
