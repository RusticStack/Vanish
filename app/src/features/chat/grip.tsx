// The handle under a box that makes it higher or lower.
import { effect, keymap, signal, View, windowSize } from "nsh";
import { focusRing, cx } from "../../ui";

const LEAST = 16;
const MOST = 640;
const STEP = 16;

/** `onResize` gets null for the height the box has by itself. */
export function Grip(props: { label: string; height: () => number; onResize: (height: number | null) => void }) {
  const most = () => Math.max(LEAST, Math.min(MOST, Math.floor(windowSize().height * 0.6)));
  const to = (height: number) => props.onResize(Math.max(LEAST, Math.min(most(), Math.round(height))));
  const focused = signal(false);
  effect(() => {
    if (!focused()) return;
    const keys = {
      up: () => to(props.height() - STEP),
      down: () => to(props.height() + STEP),
      home: () => to(LEAST),
      end: () => to(most()),
      enter: () => props.onResize(null),
    };
    return keymap.bind(keys, { when: "always", overFocused: true, repeat: true });
  });
  // Where the top of the box is on screen while the pointer holds its lower edge.
  let top = 0;
  return (
    <View
      class={cx("group h-3 w-full select-none items-center justify-center rounded-sm", focusRing)}
      style={{ cursor: "row-resize" }}
      focusable
      testID="grip"
      role="adjustable"
      accessibilityLabel={props.label}
      accessibilityHint="Drag, or use the arrow keys. Enter restores the height."
      accessibilityValue={{ min: LEAST, max: Math.max(props.height(), most()), now: props.height() }}
      onFocus={() => focused.set(true)}
      onBlur={() => focused.set(false)}
      onPress={(event) => {
        if (event.clickCount === 2) props.onResize(null);
      }}
      onStartShouldSetResponder={() => true}
      onResponderGrant={(event) => {
        top = event.pageY - props.height();
      }}
      onResponderMove={(event) => to(event.pageY - top)}
      onResponderTerminationRequest={() => false}
    >
      <View class="h-0.5 w-8 rounded-full bg-muted-foreground/35 group-hover:bg-muted-foreground" />
    </View>
  );
}
