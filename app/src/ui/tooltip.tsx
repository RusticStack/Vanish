import { Text, type JSX } from "nsh";
import { Tooltip as Base } from "nsh/base";
import { popupMargin, popupSurface } from "./cx";
import { onPhone } from "./form";
import { Kbd } from "./kbd";

/** The bubble for an element's `tooltip` prop: `<View tooltip={tooltip("Close", "mod+w")}>`. */
export function tooltip(label: string, keys?: string, placement: "top" | "bottom" | "left" | "right" = "bottom"): JSX.Element {
  // Nothing hovers over a phone.
  if (onPhone()) return null;
  return (
    <Base
      placement={placement}
      offset={6}
      margin={popupMargin}
      delay={500}
      class={`${popupSurface} flex-row items-center gap-2 rounded-md px-2 py-1 transition-opacity duration-100`}
      startingClass="opacity-0"
      endingClass="opacity-0"
    >
      <Text class="max-w-70 text-xs text-popover-foreground">{label}</Text>
      <If when={keys}>{(keys) => <Kbd keys={keys()} />}</If>
    </Base>
  );
}
