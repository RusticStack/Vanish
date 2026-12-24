import { effect, type JSX } from "nsh";
import { ResizablePanel, ResizablePanelGroup, type ResizeHandleContext, type ResizeHandleState } from "nsh/base";
import { cx } from "./cx";

function Edge(props: { handle: ResizeHandleContext; onEdge: (index: number, state: ResizeHandleState) => void }) {
  effect(() => props.onEdge(props.handle.index, props.handle.state));
  return null;
}

/**
 * Panels with draggable edges, side by side or stacked. Each child is a
 * `SplitPanel`; a double click on an edge restores the panel's size. `onEdge` hears how far
 * the pointer has gone with an edge.
 */
export function Split(props: { axis?: "horizontal" | "vertical"; children: JSX.Element; class?: string; onResize?: (sizes: number[]) => void; onEdge?: (index: number, state: ResizeHandleState) => void }) {
  return (
    <ResizablePanelGroup
      axis={props.axis ?? "horizontal"}
      class={cx("min-h-0 min-w-0 flex-1", props.class)}
      handleClass={(props.axis ?? "horizontal") === "horizontal" ? "h-full w-px bg-border" : "h-px w-full bg-border"}
      handleAccessibilityLabel="Resize"
      onResize={(event) => props.onResize?.(event.sizes)}
      renderHandle={props.onEdge ? (handle) => <Edge handle={handle} onEdge={props.onEdge!} /> : undefined}
    >
      {props.children}
    </ResizablePanelGroup>
  );
}

export { ResizablePanel as SplitPanel };
