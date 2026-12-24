import type { ViewRef } from "nsh";
import { ShortcutInput as Base } from "nsh/base";
import { cx, focusRing } from "./cx";

/** Records a shortcut: focused, the next keys pressed are its value (`"mod+shift+t"`, `""` for none). Escape stops it. */
export function ShortcutInput(props: {
  value: string;
  placeholder?: string;
  accessibilityLabel: string;
  disabled?: boolean;
  class?: string;
  ref?: (node: ViewRef) => void;
  onChange: (keys: string) => void;
  onFocus?: () => void;
  onBlur?: () => void;
}) {
  return (
    <Base
      ref={(node: ViewRef) => props.ref?.(node)}
      value={props.value}
      placeholder={props.placeholder ?? "Press keys"}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel}
      class={cx(
        "h-7 min-w-24 items-center justify-center rounded-lg border border-input bg-input/32 px-2 text-xs font-medium text-foreground data-empty:text-muted-foreground hover:bg-input/64 focus:border-ring disabled:opacity-64",
        focusRing,
        props.class,
      )}
      // Ctrl is saved as the key that is Cmd on a Mac, so that a shortcut works on every computer.
      onChange={(event) => props.onChange(event.value.replace(/\bctrl\b/, "mod"))}
      onFocus={() => props.onFocus?.()}
      onBlur={() => props.onBlur?.()}
    />
  );
}
