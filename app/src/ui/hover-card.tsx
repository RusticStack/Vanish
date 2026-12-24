import { type JSX } from "nsh";
import { HoverCard as Base } from "nsh/base";
import { cx, popupFrom, popupSurface, popupTransition } from "./cx";

/** Details that open beside what the pointer rests on. Everything in it is reachable another way. */
export function HoverCard(props: {
  trigger: JSX.Element;
  children: JSX.Element;
  placement?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  disabled?: boolean;
  class?: string;
}) {
  return (
    <Base
      trigger={props.trigger}
      open={props.disabled ? false : null}
      openDelay={600}
      closeDelay={150}
      placement={props.placement ?? "right"}
      align={props.align ?? "start"}
      offset={8}
      popupClass={cx(popupSurface, popupTransition, "max-w-80 p-3", props.class)}
      popupStartingClass={popupFrom}
      popupEndingClass="opacity-0"
    >
      {props.children}
    </Base>
  );
}
