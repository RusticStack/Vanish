// The intro's frames as pure functions of the time in seconds, on a 1280 by 720 stage.
// Ported from the brand draft (its index.html): change timing there and here.
import { Path2D, type CanvasRenderingContext2D } from "nsh";
import { byline, rusticMark, rusticWord, slogan, vanishWord } from "./art";
import { mark } from "./mark";

export const BACK = "#161616";
const RUST = mark.color;
const HOT = mark.hot;
const PAPER = mark.paper;
const LINE = "#ababab";

/** Seconds: the first start (RusticStack, then Vanish), Vanish alone, and every later start. */
export const FULL_SECONDS = 5.6;
export const VANISH_SECONDS = 2.4;
export const QUICK_SECONDS = 0.35;
const RUSTIC_SECONDS = 2.9;
const FADE_SECONDS = 0.3;

const clamp = (t: number, from: number, span: number) => Math.min(1, Math.max(0, (t - from) / span));
const out = (x: number) => 1 - Math.pow(1 - x, 4);
const lerp = (a: number, b: number, x: number) => a + (b - a) * x;
const channel = (color: string, at: number) => parseInt(color.slice(at, at + 2), 16);
const mix = (a: string, b: string, x: number) =>
  `rgb(${[1, 3, 5].map((at) => Math.round(lerp(channel(a, at), channel(b, at), x))).join(",")})`;

const paths = new Map<string, Path2D>();
function path(data: string) {
  let parsed = paths.get(data);
  if (!parsed) paths.set(data, (parsed = new Path2D(data)));
  return parsed;
}

type Cx = CanvasRenderingContext2D;

/** Runs `draw` with its own transform, clip and alpha. */
function layer(cx: Cx, draw: () => void) {
  cx.save();
  draw();
  cx.restore();
}

function clipFrom(cx: Cx, edge: number) {
  cx.beginPath();
  cx.rect(edge, 0, 1280, 720);
  cx.clip();
}

function sparks(cx: Cx, x: number, y: number, big: number, since: number, reach: number) {
  const a = 1 - since / 0.22;
  layer(cx, () => {
    cx.globalAlpha = a * (cx.globalAlpha as number);
    cx.strokeStyle = HOT;
    cx.lineWidth = 0.6 * big;
    for (const side of [-1, 1]) {
      const from = x + side * (reach + 60 * since) * big;
      for (const slope of [-0.05, -0.45, -0.95]) {
        const length = Math.hypot(1, slope);
        const dx = side / length;
        const dy = slope / length;
        cx.beginPath();
        cx.moveTo(from + dx * 2 * big, y + dy * 2 * big);
        cx.lineTo(from + dx * (2 + 5 * a) * big, y + dy * (2 + 5 * a) * big);
        cx.stroke();
      }
    }
  });
}

/** RusticStack: three slices of its mark fall into place, then the name and slogan. */
function rustic(cx: Cx, t: number) {
  const pieces = [
    { top: 20, bottom: 32, lands: 0.42 },
    { top: 12, bottom: 20, lands: 0.66 },
    { top: 0, bottom: 12, lands: 0.9 },
  ];
  const FALL = 0.24;
  const SPREAD = 1.12;
  const K = 640 / 181.5;
  const part = out(clamp(t, SPREAD, 0.55));
  const big = lerp(1.6, 1, part) * K;
  const middle = 360 - 9 * K * part;
  const left = lerp(640 - 14 * big, 640 - 90.75 * K, part);
  const top = middle - 16 * big;
  for (const piece of pieces) {
    const fall = clamp(t, piece.lands - FALL, FALL);
    if (fall <= 0) continue;
    const since = t - piece.lands;
    let y = -(1 - fall * fall) * (top + 40 * big);
    // Every landing shakes the pieces below it.
    for (const other of pieces) {
      const hit = t - other.lands;
      if (hit >= 0 && other.top <= piece.top) y += 1.3 * big * Math.exp(-hit * 16) * Math.sin(hit * 42);
    }
    layer(cx, () => {
      cx.translate(left, top + y);
      cx.scale(big, big);
      cx.beginPath();
      cx.rect(0, piece.top, 28, piece.bottom - piece.top + 0.05);
      cx.clip();
      cx.fillStyle = mix(HOT, RUST, clamp(since, 0, 0.4));
      cx.fill(path(rusticMark));
    });
    if (since >= 0 && since < 0.22) sparks(cx, left + 14 * big, top + piece.bottom * big, big, since, 15);
  }
  const word = out(clamp(t, SPREAD + 0.06, 0.6));
  if (word > 0) {
    layer(cx, () => {
      clipFrom(cx, left + 28 * big + 3 * K);
      cx.translate(left + 35.5 * K - (1 - word) * 46 * K, middle - 16 * K);
      cx.scale(K, K);
      cx.translate(-35.5 + rusticWord.dx, rusticWord.dy);
      cx.scale(rusticWord.scale, rusticWord.scale);
      cx.globalAlpha = word;
      cx.fillStyle = PAPER;
      cx.fill(path(rusticWord.path));
    });
  }
  const line = out(clamp(t, SPREAD + 0.42, 0.5));
  if (line > 0) {
    const height = 7.4 * K;
    const width = (height * 1430) / 80;
    layer(cx, () => {
      cx.translate(640 - width / 2, middle + (28 + 4 * (1 - line)) * K);
      cx.scale(width / 18768, width / 18768);
      cx.translate(0, 800);
      cx.globalAlpha = line;
      cx.fillStyle = LINE;
      cx.fill(path(slogan));
    });
  }
}

const { left: L, foot: F, right: R, solid: SOLID, pieces: PIECES } = mark.draw;
const ARM = Math.hypot(R[0] - F[0], R[1] - F[1]);
/** The point a distance along the right arm, from the foot. */
const arm = (d: number): [number, number] => [F[0] + ((R[0] - F[0]) * d) / ARM, F[1] + ((R[1] - F[1]) * d) / ARM];

function strokeMark(cx: Cx, color: string, from: readonly [number, number], to: readonly [number, number]) {
  cx.strokeStyle = color;
  cx.beginPath();
  cx.moveTo(from[0], from[1]);
  cx.lineTo(to[0], to[1]);
  cx.stroke();
}

function dot(cx: Cx, at: readonly [number, number], radius: number, color: string) {
  cx.fillStyle = color;
  cx.beginPath();
  cx.arc(at[0], at[1], radius, 0, Math.PI * 2);
  cx.fill();
}

/** Vanish: the V lands, its right arm breaks up and drifts off, the word slides out. */
export function vanish(cx: Cx, t: number) {
  const K = (640 / 181.5) * 1.25;
  const LAND = 0.3;
  const UP = 0.36;
  const BREAK = 0.92;
  const SPREAD = 1.22;
  const total = 33 + vanishWord.width;
  const part = out(clamp(t, SPREAD, 0.55));
  const big = lerp(1.75, 1, part) * K;
  const middle = 352 - 6 * K * part;
  const left = lerp(640 - 14 * big, 640 - (total / 2) * K, part);
  const top = middle - 16 * big;
  const fall = clamp(t, LAND - 0.24, 0.24);
  if (fall <= 0) return;
  const hit = t - LAND;
  let y = -(1 - fall * fall) * (top + 40 * big);
  if (hit >= 0) y += 1.6 * big * Math.exp(-hit * 16) * Math.sin(hit * 42);
  const heat = mix(HOT, RUST, clamp(hit, 0, 0.4));
  const up = out(clamp(t, UP, 0.34));
  const solid = t < BREAK ? ARM * up : lerp(ARM, SOLID, out(clamp(t, BREAK, 0.16)));
  layer(cx, () => {
    cx.translate(left, top + y);
    cx.scale(big, big);
    cx.lineWidth = mark.stroke;
    cx.lineCap = "round";
    cx.lineJoin = "round";
    if (up > 0) {
      if (t < BREAK + 0.2) strokeMark(cx, mix(HOT, RUST, clamp(t, UP + 0.12, 0.45)), F, arm(solid));
      else strokeMark(cx, RUST, F, arm(SOLID));
    }
    strokeMark(cx, heat, L, F);
    if (t < BREAK) return;
    PIECES.forEach(([distance, radius, stays, dx, dy], i) => {
      const go = clamp(t, BREAK + 0.02 * i, stays ? 0.42 : 0.62);
      const at = arm(distance);
      if (stays) dot(cx, at, lerp(3, radius, out(go)), mix(HOT, RUST, clamp(go, 0, 0.8)));
      else if (go < 1) {
        const d = out(go);
        dot(cx, [at[0] + dx * d, at[1] + dy * d], radius * (1 - go), mix(HOT, RUST, clamp(go, 0, 0.6)));
      }
    });
  });
  if (hit >= 0 && hit < 0.22) sparks(cx, left + 14 * big, top + 32 * big, big, hit, 6);
  const word = out(clamp(t, SPREAD + 0.06, 0.6));
  if (word > 0) {
    layer(cx, () => {
      clipFrom(cx, left + 27 * big);
      cx.translate(left + 34 * K - (1 - word) * 40 * K, middle + 9 * K);
      cx.scale(K, K);
      cx.globalAlpha = word;
      cx.fillStyle = PAPER;
      cx.fill(path(vanishWord.path));
    });
  }
  const line = out(clamp(t, SPREAD + 0.42, 0.5));
  if (line > 0) {
    layer(cx, () => {
      cx.translate(640 - (byline.width * 0.86 * K) / 2, middle + (29 + 4 * (1 - line)) * K);
      cx.scale(0.86 * K, 0.86 * K);
      cx.globalAlpha = line;
      cx.fillStyle = LINE;
      cx.fill(path(byline.path));
    });
  }
}

/** The first start: RusticStack, a short fade, then Vanish. */
export function full(cx: Cx, t: number) {
  if (t < RUSTIC_SECONDS) return rustic(cx, t);
  const faded = clamp(t, RUSTIC_SECONDS, FADE_SECONDS);
  if (faded < 1) {
    return layer(cx, () => {
      cx.globalAlpha = 1 - faded;
      rustic(cx, RUSTIC_SECONDS);
    });
  }
  vanish(cx, t - RUSTIC_SECONDS - FADE_SECONDS);
}

/** Every later start: the mark's right arm breaks into its dots. */
export function quick(cx: Cx, t: number) {
  const K = (640 / 181.5) * 1.25 * 1.4;
  const shown = out(clamp(t, 0, 0.2));
  const broke = out(clamp(t, 0.05, 0.3));
  layer(cx, () => {
    cx.translate(640 - 14 * K, 352 - 16 * K);
    cx.scale(K, K);
    cx.globalAlpha = shown;
    cx.lineWidth = mark.stroke;
    cx.lineCap = "round";
    cx.lineJoin = "round";
    cx.strokeStyle = RUST;
    const end = arm(lerp(20, SOLID, broke));
    cx.beginPath();
    cx.moveTo(L[0], L[1]);
    cx.lineTo(F[0], F[1]);
    cx.lineTo(end[0], end[1]);
    cx.stroke();
    for (const [distance, radius, stays] of PIECES) {
      if (stays) dot(cx, arm(lerp(17, distance, broke)), radius * broke, RUST);
    }
  });
}
