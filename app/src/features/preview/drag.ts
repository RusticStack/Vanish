// Dragging something with the mouse or a finger.
import type { GestureResponderEvent } from "nsh";

/** Handlers for the view that is dragged. `by` counts from where the drag began. */
export function drag<T>(handlers: { start: () => T; move: (from: T, by: { x: number; y: number }) => void; end?: () => void }) {
  let from: T;
  let at = { x: 0, y: 0 };
  return {
    onStartShouldSetResponder: () => true,
    onResponderTerminationRequest: () => false,
    onResponderGrant: (event: GestureResponderEvent) => {
      at = { x: event.pageX, y: event.pageY };
      from = handlers.start();
      return true;
    },
    onResponderMove: (event: GestureResponderEvent) => handlers.move(from, { x: event.pageX - at.x, y: event.pageY - at.y }),
    onResponderRelease: () => handlers.end?.(),
    onResponderTerminate: () => handlers.end?.(),
  };
}
