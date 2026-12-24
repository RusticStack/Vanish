import { Text, View } from "nsh";
import { Radio as Base, RadioGroup as Group } from "nsh/base";
import { cx, focusRing } from "./cx";
import { onPhone } from "./form";

export interface RadioOption {
  value: string;
  label: string;
  description?: string;
  disabled?: boolean;
}

/** One choice of a few, all in view. */
export function RadioGroup(props: {
  options: readonly RadioOption[];
  value: string;
  accessibilityLabel: string;
  axis?: "vertical" | "horizontal";
  disabled?: boolean;
  class?: string;
  onChange?: (value: string) => void;
}) {
  return (
    <Group
      axis={props.axis ?? "vertical"}
      accessibilityLabel={props.accessibilityLabel}
      class={cx(props.axis === "horizontal" ? "flex-row gap-4" : "gap-2", props.class)}
    >
      <Each of={props.options} key={(option) => option.value}>
        {(option) => (
          <Base
            checked={props.value === option().value}
            disabled={props.disabled || option().disabled}
            accessibilityLabel={option().label}
            class={cx("flex-row items-center rounded disabled:opacity-64", onPhone() ? "min-h-12 gap-3" : "gap-2", focusRing)}
            onChange={(event) => {
              if (event.checked) props.onChange?.(option().value);
            }}
          >
            <View
              class={cx(
                onPhone() ? "size-5" : "size-4",
                "shrink-0 items-center justify-center rounded-full border",
                props.value === option().value ? "border-primary bg-primary" : "border-input bg-input/32",
              )}
            >
              <View class={cx(onPhone() ? "size-2" : "size-1.5", "rounded-full", props.value === option().value && "bg-primary-foreground")} />
            </View>
            <View class="min-w-0 shrink">
              <Text class={cx("text-foreground", onPhone() ? "text-base" : "text-sm")}>{option().label}</Text>
              <If when={option().description}>{(description) => <Text class="text-xs text-muted-foreground">{description()}</Text>}</If>
            </View>
          </Base>
        )}
      </Each>
    </Group>
  );
}
