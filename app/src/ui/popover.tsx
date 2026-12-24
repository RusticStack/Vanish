import { signal, type JSX } from "nsh";
import { Popover as Base } from "nsh/base";
import { cx, popupFrom, popupMargin, popupSurface, popupTransition } from "./cx";
import { onPhone } from "./form";
import { BottomSheet } from "./sheet";

const widths = { auto: "", sm: "w-64", md: "w-80", lg: "w-96" };
const paddings = { default: "p-4", compact: "px-3 py-2", none: "" };

export interface PopoverProps {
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
  /** On a phone the content reaches the sheet's edges. */
  flush?: boolean;
  /** What a phone's sheet is called for screen readers. */
  title?: string;
}

/** Content that floats beside its trigger until a press outside or Escape; on a phone a sheet at the bottom. */
export function Popover(props: PopoverProps) {
  return onPhone() ? <PhonePopover {...props} /> : <Floating {...props} />;
}

function PhonePopover(props: PopoverProps) {
  const own = signal(false);
  const change = (open: boolean) => {
    own.set(open);
    props.onOpenChange?.(open);
  };
  return (
    <>
      {/* It only hears the press on the trigger; the sheet is what opens. */}
      <Base trigger={props.trigger} open={false} onOpenChange={(event) => event.open && change(true)}>
        {null}
      </Base>
      <BottomSheet open={props.open ?? own()} onOpenChange={change} onClosed={props.onClosed} title={props.title ?? "Options"} padding={props.flush ? undefined : props.padding === "none" ? "px-2" : "px-4"}>
        {props.children}
      </BottomSheet>
    </>
  );
}

function Floating(props: PopoverProps) {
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
