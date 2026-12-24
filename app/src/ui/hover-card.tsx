import { cleanup, linkedSignal, Overlay, signal, untracked, View, type JSX, type ViewRef } from "nsh";
import { cx, popupFrom, popupMargin, popupSurface, popupTransition } from "./cx";
import { onPhone } from "./form";
import { menusOpened } from "./menu";

const OPEN_AFTER = 600;
const CLOSE_AFTER = 150;
/** As long as the popup's transition. */
const EXIT = 150;

interface HoverCardProps {
  trigger: JSX.Element;
  children: JSX.Element;
  placement?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  disabled?: boolean;
  class?: string;
}

/**
 * Details that open beside what the pointer rests on; a finger rests on nothing. Everything in it
 * is reachable another way.
 * Not `nsh/base`'s: while that one shows, a right click only closes it and opens no menu.
 */
export function HoverCard(props: HoverCardProps) {
  return onPhone() ? props.trigger : <Card {...props} />;
}

function Card(props: HoverCardProps) {
  const anchor = signal<ViewRef | null>(null);
  // An opened menu and `disabled` close it at once.
  const state = linkedSignal<"closed" | "entering" | "open" | "closing">(() => (menusOpened(), props.disabled, "closed"));
  const now = () => untracked(state);
  let timer: ReturnType<typeof setTimeout> | null = null;
  const stop = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };
  const after = (delay: number, then: () => void) => {
    stop();
    timer = setTimeout(() => {
      timer = null;
      then();
    }, delay);
  };
  const open = () => {
    state.set("entering");
    requestAnimationFrame(() => now() === "entering" && state.set("open"));
  };
  const close = () => {
    if (now() === "closed") return;
    state.set("closing");
    after(EXIT, () => state.set("closed"));
  };
  // Moves and not `onMouseEnter`: what slides under a resting pointer is not asked about.
  const move = () => {
    if (now() === "closing") state.set("open");
    if (now() !== "closed") return stop();
    if (timer !== null || props.disabled) return;
    const menus = untracked(menusOpened);
    after(OPEN_AFTER, () => !props.disabled && menus === untracked(menusOpened) && open());
  };
  const leave = () => {
    if (now() === "closed") stop();
    else if (now() !== "closing") after(CLOSE_AFTER, close);
  };
  cleanup(stop);
  return (
    <View ref={anchor.set} onMouseMove={move} onMouseLeave={leave}>
      {props.trigger}
      <If when={state() !== "closed"}>
        <Overlay
          anchor={anchor()}
          placement={props.placement ?? "right"}
          align={props.align ?? "start"}
          offset={8}
          margin={popupMargin}
          closing={state() === "closing"}
          onCancel={close}
          class={cx(popupSurface, popupTransition, "max-w-80 p-3", state() === "entering" && popupFrom, state() === "closing" && "opacity-0", props.class)}
          onMouseMove={() => now() !== "closing" && stop()}
          onMouseLeave={leave}
        >
          {props.children}
        </Overlay>
      </If>
    </View>
  );
}
