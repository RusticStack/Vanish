// A picture that a click, the wheel, a pinch or the keys make larger, and that can be moved.
import { Image, keymap, signal, untracked, View } from "nsh";
import { cx } from "./cx";

const LARGEST = 8;
/** How far an arrow key moves a picture that is larger than the window. */
const PAN = 40;
/** A mouse wheel's notch in points. */
const NOTCH = 40;
/** Moved this far, a press is a drag. */
const SLOP = 4;

interface Spot {
  x: number;
  y: number;
}

/** A picture's place: how much larger than fitted it is, and how far its middle is off. */
function placing(area: () => { width: number; height: number }) {
  const natural = signal<{ width: number; height: number } | null>(null);
  const zoom = signal(1);
  const off = signal<Spot>({ x: 0, y: 0 });
  const fitted = () => {
    const { width, height } = area();
    const now = natural();
    if (!now) return { width, height };
    const scale = Math.min(1, width / now.width, height / now.height);
    return { width: now.width * scale, height: now.height * scale };
  };
  const within = (spot: Spot, scale: number): Spot => {
    const { width, height } = fitted();
    const x = Math.max(0, (width * scale - area().width) / 2);
    const y = Math.max(0, (height * scale - area().height) / 2);
    return { x: Math.min(x, Math.max(-x, spot.x)), y: Math.min(y, Math.max(-y, spot.y)) };
  };
  /** The spot of the area at `at` stays where it is. */
  const to = (wanted: number, at?: Spot) =>
    untracked(() => {
      const next = Math.min(LARGEST, Math.max(1, wanted));
      const { width, height } = area();
      const from = at ? { x: at.x - width / 2, y: at.y - height / 2 } : { x: 0, y: 0 };
      const grown = next / zoom();
      const spot = within({ x: from.x - (from.x - off().x) * grown, y: from.y - (from.y - off().y) * grown }, next);
      zoom.set(next);
      off.set(spot);
    });
  return {
    natural,
    zoom,
    to,
    times: (factor: number, at?: Spot) => to(untracked(zoom) * factor, at),
    turn: (at?: Spot) => to(untracked(zoom) > 1 ? 1 : 2, at),
    move: (x: number, y: number) => untracked(() => off.set(within({ x: off().x + x, y: off().y + y }, zoom()))),
    style: () => {
      const { width, height } = fitted();
      const scale = zoom();
      return {
        left: (area().width - width * scale) / 2 + off().x,
        top: (area().height - height * scale) / 2 + off().y,
        width: width * scale,
        height: height * scale,
      };
    },
  };
}

/** `onStep`: the left and right arrows while the picture is fitted. */
export function Zoomable(props: { src: string; name: string; onError: () => void; onStep: (by: number) => void }) {
  const area = signal({ width: 0, height: 0 });
  const place = placing(area);
  let held: Spot | null = null;
  let dragged = false;
  const large = () => untracked(place.zoom) > 1;
  keymap.bind({
    left: () => (large() ? place.move(PAN, 0) : props.onStep(-1)),
    right: () => (large() ? place.move(-PAN, 0) : props.onStep(1)),
    up: () => place.move(0, PAN),
    down: () => place.move(0, -PAN),
    plus: () => place.times(1.5),
    "=": () => place.times(1.5),
    "-": () => place.times(1 / 1.5),
    "0": () => place.to(1),
  });
  return (
    <View
      class="h-full w-full overflow-hidden"
      onLayout={(event) => {
        area.set({ width: event.bounds.size.width, height: event.bounds.size.height });
        place.to(1);
      }}
      onWheel={(event) => {
        const unit = event.deltaMode === "lines" ? NOTCH : 1;
        if (event.modifiers.control) place.times(Math.exp((-event.delta.y * unit) / 200), event.position);
        else place.move(-event.delta.x * unit, -event.delta.y * unit);
      }}
      onPinch={(event) => place.times(1 + event.delta, event.position)}
      onMouseMove={(event) => {
        if (event.pressedButton !== "left") {
          held = null;
          return;
        }
        if (held) {
          const [x, y] = [event.position.x - held.x, event.position.y - held.y];
          if (!dragged && Math.hypot(x, y) <= SLOP) return;
          dragged = true;
          place.move(x, y);
        } else dragged = false;
        held = event.position;
      }}
    >
      <View
        role="button"
        class={cx("absolute rounded-lg focus-visible:ring-2 focus-visible:ring-ring", place.zoom() > 1 ? "cursor-grab" : "cursor-zoom-in")}
        style={place.style()}
        accessibilityLabel={`${props.name}, zoomable image`}
        accessibilityHint="Click to zoom in or return to fit. Pinch or Ctrl+scroll to zoom, scroll or drag to pan. Use Enter to toggle zoom, plus or minus to zoom, and 0 to fit."
        accessibilityValue={{ text: `${Math.round(place.zoom() * 100)}% zoom` }}
        onPress={(event) => {
          if (dragged) {
            dragged = false;
            return;
          }
          const { left, top } = untracked(place.style);
          place.turn(event.clickCount > 0 ? { x: left + event.position.x, y: top + event.position.y } : undefined);
        }}
      >
        <Image src={props.src} class="h-full w-full rounded-lg object-contain" onLoad={(event) => place.natural.set(event.size)} onError={props.onError} />
      </View>
    </View>
  );
}
