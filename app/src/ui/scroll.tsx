import { Scroll, type JSX } from "nsh";
import { Scrollbar } from "nsh/base";
import { cx } from "./cx";

const thumb = "rounded-full bg-scrollbar-thumb hover:bg-scrollbar-thumb-hover";

// Every scroll view and list of the app draws this 6 point bar.
Scrollbar.setTheme({
  mode: "scrolling",
  vertical: { class: "w-1.5", thumbClass: `w-full ${thumb}` },
  horizontal: { class: "h-1.5", thumbClass: `h-full ${thumb}` },
});

/** Content taller than its box. Use `List` for long data. */
export function ScrollArea(props: {
  children: JSX.Element;
  contentClass?: string;
  class?: string;
}) {
  return (
    <Scroll
      // Without it the first tap beside a text field only closes a phone's keyboard.
      keyboardShouldPersistTaps="handled"
      class={cx("min-h-0 min-w-0", props.class ?? "flex-1")}
      contentClass={props.contentClass}
    >
      {props.children}
    </Scroll>
  );
}
