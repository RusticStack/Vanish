import { type JSX } from "nsh";
import { HoverCard as Base } from "nsh/base";
import { cx, popupFrom, popupSurface, popupTransition } from "./cx";
import { onPhone } from "./form";

interface HoverCardProps {
  trigger: JSX.Element;
  children: JSX.Element;
  placement?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  disabled?: boolean;
  class?: string;
}

/** Details that open beside what the pointer rests on; a finger rests on nothing. Everything in it is reachable another way. */
export function HoverCard(props: HoverCardProps) {
  return onPhone() ? props.trigger : <Card {...props} />;
}

function Card(props: HoverCardProps) {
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
