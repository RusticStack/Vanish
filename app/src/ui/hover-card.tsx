import { cleanup, linkedSignal, Overlay, signal, untracked, View, type JSX, type ViewRef } from "nsh";
import { cx, popupSurface } from "./cx";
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
  const state = linkedSignal<"closed" | "open" | "closing">(() => (menusOpened(), props.disabled, "closed"));
  let timer: ReturnType<typeof setTimeout> | undefined;
  const after = (delay: number, then: () => void) => {
    clearTimeout(timer);
    timer = setTimeout(then, delay);
  };
  const close = () => {
    if (untracked(state) !== "open") return;
    state.set("closing");
    after(EXIT, () => state.set("closed"));
  };
  const enter = () => {
    if (untracked(state) !== "closed") {
      clearTimeout(timer);
      return state.set("open");
    }
    const menus = untracked(menusOpened);
    after(OPEN_AFTER, () => !props.disabled && menus === untracked(menusOpened) && state.set("open"));
  };
  const leave = () => {
    if (untracked(state) === "open") after(CLOSE_AFTER, close);
    else if (untracked(state) === "closed") clearTimeout(timer);
  };
  cleanup(() => clearTimeout(timer));
  return (
    <View ref={anchor.set} onMouseEnter={enter} onMouseLeave={leave}>
      {props.trigger}
      <If when={state() !== "closed"}>
        <Overlay
          anchor={anchor()}
          placement={props.placement ?? "right"}
          align={props.align ?? "start"}
          offset={8}
          margin={8}
          closing={state() === "closing"}
          onCancel={close}
          class={cx(popupSurface, "max-w-80 p-3 transition duration-150 motion-reduce:transition-none starting:opacity-0 starting:translate-y-1", state() === "closing" && "opacity-0", props.class)}
          onMouseEnter={() => untracked(state) === "open" && clearTimeout(timer)}
          onMouseLeave={leave}
        >
          {props.children}
        </Overlay>
      </If>
    </View>
  );
}
