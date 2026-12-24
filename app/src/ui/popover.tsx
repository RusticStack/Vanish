import { type JSX } from "nsh";
import { Popover as Base } from "nsh/base";
import { cx, popupFrom, popupMargin, popupSurface, popupTransition } from "./cx";

const widths = { auto: "", sm: "w-64", md: "w-80", lg: "w-96" };
const paddings = { default: "p-4", compact: "px-3 py-2", none: "" };

/** Content that floats beside its trigger until a press outside or Escape. */
export function Popover(props: {
  trigger: JSX.Element;
  children: JSX.Element;
  width?: keyof typeof widths;
  padding?: keyof typeof paddings;
  align?: "start" | "center" | "end";
  placement?: "top" | "bottom" | "left" | "right";
  open?: boolean;
  class?: string;
  onOpenChange?: (open: boolean) => void;
  /** It is gone and has given the focus back. */
  onClosed?: () => void;
}) {
  return (
    <Base
      trigger={props.trigger}
      open={props.open ?? null}
      align={props.align}
      placement={props.placement}
      offset={4}
      margin={popupMargin}
      popupClass={cx(popupSurface, popupTransition, widths[props.width ?? "auto"], paddings[props.padding ?? "default"], props.class)}
      popupStartingClass={popupFrom}
      popupEndingClass="opacity-0"
      onOpenChange={(event) => props.onOpenChange?.(event.open)}
      onClose={() => props.onClosed?.()}
    >
      {props.children}
    </Base>
  );
}
