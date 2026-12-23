import { type JSX } from "nsh";
import { ResizablePanel, ResizablePanelGroup } from "nsh/base";
import { cx } from "./cx";

/**
 * Panels with draggable edges, side by side or stacked. Each child is a
 * `SplitPanel`; a double click on an edge restores the panel's size.
 */
export function Split(props: { axis?: "horizontal" | "vertical"; children: JSX.Element; class?: string; onResize?: (sizes: number[]) => void }) {
  return (
    <ResizablePanelGroup
      axis={props.axis ?? "horizontal"}
      class={cx("min-h-0 min-w-0 flex-1", props.class)}
      handleClass={(props.axis ?? "horizontal") === "horizontal" ? "h-full w-px bg-border" : "h-px w-full bg-border"}
      handleAccessibilityLabel="Resize"
      onResize={(event) => props.onResize?.(event.sizes)}
    >
      {props.children}
    </ResizablePanelGroup>
  );
}

export { ResizablePanel as SplitPanel };
