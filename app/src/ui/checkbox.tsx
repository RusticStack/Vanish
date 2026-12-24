import { Text, View } from "nsh";
import { Checkbox as Base } from "nsh/base";
import { cx, focusRingApart } from "./cx";
import { onPhone } from "./form";
import { Icon } from "./icon";

const box = onPhone() ? "size-5" : "size-4";

export function Checkbox(props: {
  checked: boolean;
  indeterminate?: boolean;
  /** The text beside the box. Without it, give `accessibilityLabel`. */
  label?: string;
  accessibilityLabel?: string;
  disabled?: boolean;
  testID?: string;
  class?: string;
  onChange?: (checked: boolean) => void;
}) {
  return (
    <Base
      checked={props.checked}
      indeterminate={props.indeterminate}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel ?? props.label ?? null}
      testID={props.testID}
      hitSlop={onPhone() ? 12 : undefined}
      class={cx("flex-row items-center rounded disabled:opacity-64", onPhone() ? "min-h-6 gap-3" : "gap-2", focusRingApart, props.class)}
      indicatorClass={cx(box, "shrink-0 items-center justify-center rounded border border-input bg-input/32 checked:border-primary checked:bg-primary indeterminate:border-primary indeterminate:bg-primary")}
      indicator={
        props.indeterminate ? (
          <Icon name="minus" size="xs" tone="primary-foreground" />
        ) : props.checked ? (
          <Icon name="check" size="xs" tone="primary-foreground" />
        ) : (
          <View />
        )
      }
      onChange={(event) => props.onChange?.(event.checked)}
    >
      <If when={props.label}>{(label) => <Text class={cx("text-foreground", onPhone() ? "text-base" : "text-sm")}>{label()}</Text>}</If>
    </Base>
  );
}

/** Only the box, for a row that is the checkbox itself. */
export function CheckMark(props: { checked: boolean }) {
  return (
    <View class={cx(box, "shrink-0 items-center justify-center rounded border", props.checked ? "border-primary bg-primary" : "border-input bg-input/32")} accessibilityElementsHidden>
      {props.checked ? <Icon name="check" size="xs" tone="primary-foreground" /> : null}
    </View>
  );
}
