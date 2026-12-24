import { Text, View } from "nsh";
import { Checkbox as Base } from "nsh/base";
import { cx, focusRingApart } from "./cx";
import { Icon } from "./icon";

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
      class={cx("flex-row items-center gap-2 rounded disabled:opacity-64", focusRingApart, props.class)}
      indicatorClass="size-4 shrink-0 items-center justify-center rounded border border-input bg-input/32 checked:border-primary checked:bg-primary indeterminate:border-primary indeterminate:bg-primary"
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
      <If when={props.label}>{(label) => <Text class="text-sm text-foreground">{label()}</Text>}</If>
    </Base>
  );
}

/** Only the box, for a row that is the checkbox itself. */
export function CheckMark(props: { checked: boolean }) {
  return (
    <View class={cx("size-4 shrink-0 items-center justify-center rounded border", props.checked ? "border-primary bg-primary" : "border-input bg-input/32")} accessibilityElementsHidden>
      {props.checked ? <Icon name="check" size="xs" tone="primary-foreground" /> : null}
    </View>
  );
}
