// The way to the Usage page at the bottom of the sidebar. A ring for each vendor shows its limits at a glance: the upper
// half those of a few hours, the lower half those of the week.
import { Canvas, token, View, type CanvasRenderingContext2D } from "nsh";
import type { LimitRing, LimitRingHalf } from "vanish-native";
import { Button, ProviderIcon, providerLabels } from "../ui";
import { shortcutFor } from "./keys/engine";
import { followRings } from "./limit-rings";
import { navigate } from "./navigation";
import { setting } from "./settings";
import { dayTime } from "./time";

const SIZE = 22;
/** Between the halves, in radians on each side. */
const GAP = 0.2;
const SPAN = Math.PI - 2 * GAP;

// A limit near its end differs in width too, and one that is all but gone in the track under it.
const looks = {
  plain: { color: "foreground", width: 1.75, track: 0.2 },
  warning: { color: "warning", width: 2.5, track: 0.25 },
  error: { color: "destructive", width: 3.25, track: 0.5 },
} as const;

const showsUsed = () => setting("usageLimitsShowUsed");
const shown = (half: LimitRingHalf) => (showsUsed() ? 100 - half.left : half.left);

/** Fills from left to right, above as below. */
function draw(canvas: CanvasRenderingContext2D, half: LimitRingHalf, above: boolean) {
  const look = looks[half.tone ?? "plain"];
  const from = above ? Math.PI + GAP : GAP;
  const line = (start: number, end: number, alpha: number) => {
    canvas.globalAlpha = alpha;
    canvas.beginPath();
    canvas.arc(SIZE / 2, SIZE / 2, SIZE / 2 - 2, start, end);
    canvas.stroke();
  };
  canvas.strokeStyle = token(look.color);
  canvas.lineWidth = look.width;
  line(from, from + SPAN, look.track);
  const part = (SPAN * shown(half)) / 100;
  if (part > 0) line(above ? from : from + SPAN - part, above ? from + part : from + SPAN, half.tone ? 1 : 0.75);
}

function Ring(props: { ring: LimitRing }) {
  return (
    <View class="items-center justify-center" style={{ width: SIZE, height: SIZE }}>
      <Canvas
        class="absolute inset-0"
        accessibilityElementsHidden
        draw={(canvas) => {
          if (props.ring.short) draw(canvas, props.ring.short, true);
          if (props.ring.week) draw(canvas, props.ring.week, false);
        }}
      />
      <ProviderIcon provider={props.ring.provider} size="xs" />
    </View>
  );
}

function explain(ring: LimitRing): string {
  const now = Date.now();
  const line = (name: string, half: LimitRingHalf | null | undefined) => {
    if (!half) return null;
    const resets = half.resetsAt == null ? "" : half.resetsAt > now ? `, resets ${dayTime(half.resetsAt, now)}` : ", has reset since";
    return `${name}: ${shown(half)}% ${showsUsed() ? "used" : "left"}${resets}`;
  };
  return [ring.account ?? providerLabels[ring.provider], line("5h", ring.short), line("Week", ring.week)].filter(Boolean).join("\n");
}

export function UsageButton() {
  const rings = followRings();
  const about = () => ["Usage", ...rings().map(explain)].join("\n\n");
  return (
    <Button
      class={rings().length > 0 ? "px-0.75" : undefined}
      variant="ghost"
      size={rings().length > 0 ? "sm" : "icon-sm"}
      icon={rings().length > 0 ? undefined : "chart-no-axes-column"}
      accessibilityLabel={about().replace(/\n+/g, ". ")}
      hint={about()}
      hintSide="top"
      keys={shortcutFor("usage.open")}
      onPress={() => navigate({ name: "usage" })}
    >
      <Each of={rings()} key={(ring) => ring.provider}>{(ring) => <Ring ring={ring()} />}</Each>
    </Button>
  );
}
