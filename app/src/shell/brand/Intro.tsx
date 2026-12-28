import { Canvas, cleanup, keymap, signal, View, windowSize, type CanvasRenderingContext2D, type CanvasSize } from "nsh";
import { Button as Base, Dialog } from "nsh/base";
import { BACK, full, FULL_SECONDS, quick, QUICK_SECONDS, vanish, VANISH_SECONDS } from "./draw";

// How long the finished picture stays when motion is reduced.
const STILL_MILLISECONDS = 1200;

// "Any key". Bound as shortcuts, so that it holds wherever the focus happens to be.
const SKIP_KEYS = [...`abcdefghijklmnopqrstuvwxyz0123456789`, "space", "enter", "tab", "up", "down", "left", "right"];

/** One clock from 0 to `seconds`. It stops at the end and calls `done`. */
function clock(seconds: number, done: () => void) {
  const time = signal(0);
  let start: number | null = null;
  let frame: number | null = null;
  const tick = (now: number) => {
    start ??= now;
    const t = Math.min(seconds, (now - start) / 1000);
    time.set(t);
    if (t < seconds) frame = requestAnimationFrame(tick);
    else {
      frame = null;
      done();
    }
  };
  frame = requestAnimationFrame(tick);
  cleanup(() => {
    if (frame !== null) cancelAnimationFrame(frame);
  });
  return time;
}

/** Draws on the 1280 by 720 stage, centred and scaled to fit, over `back`. */
function stage(cx: CanvasRenderingContext2D, size: CanvasSize, back: string, frame: (cx: CanvasRenderingContext2D) => void) {
  cx.fillStyle = back;
  cx.fillRect(0, 0, size.width, size.height);
  const scale = Math.min(size.width / 1280, size.height / 720);
  cx.translate((size.width - 1280 * scale) / 2, (size.height - 720 * scale) / 2);
  cx.scale(scale, scale);
  frame(cx);
}

/**
 * The first start's intro. It covers the window while the app loads behind it;
 * any key or press ends it. With `still` it is the finished picture only.
 */
export function Intro(props: { still: boolean; onDone: () => void }) {
  let time: () => number = () => VANISH_SECONDS;
  if (props.still) {
    const timer = setTimeout(() => props.onDone(), STILL_MILLISECONDS);
    cleanup(() => clearTimeout(timer));
  } else time = clock(FULL_SECONDS, () => props.onDone());
  const bound = SKIP_KEYS.map((key) => keymap.bind(key, () => props.onDone(), { overFocused: true }));
  cleanup(() => bound.forEach((unbind) => unbind()));
  return (
    <Dialog
      open
      animation="none"
      accessibilityLabel="Vanish intro"
      backdropClass="bg-transparent"
      class="m-auto max-h-full max-w-full"
      onOpenChange={(event) => {
        if (!event.open) props.onDone();
      }}
    >
      <Base
        accessibilityLabel="Skip intro"
        style={{ width: windowSize().width, height: windowSize().height }}
        onPress={() => props.onDone()}
      >
        <Canvas
          class="h-full w-full"
          draw={(cx, size) => stage(cx, size, BACK, (c) => (props.still ? vanish(c, VANISH_SECONDS) : full(c, time())))}
        />
      </Base>
    </Dialog>
  );
}

/** Every later start: over the app, which takes input all along. */
export function QuickIntro(props: { onDone: () => void }) {
  const time = clock(QUICK_SECONDS, () => props.onDone());
  return (
    <View class="pointer-events-none absolute inset-0" accessibilityElementsHidden testID="quick-intro">
      <Canvas class="h-full w-full" draw={(cx, size) => stage(cx, size, BACK, (c) => quick(c, time()))} />
    </View>
  );
}
