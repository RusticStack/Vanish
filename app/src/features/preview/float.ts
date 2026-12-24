// Where the floating player is in the chat and how large, without its drawing.
import type { Box } from "../../shell/api";

export const GAP = 12;
/** The bar over the page and the one under it. */
export const BARS = 32 + 28;
/** Room for the buttons of the bar, and a page that can still be read. */
const LEAST = { width: 160, height: 150 };
const START = 320;

export interface Frame extends Box {
  x: number;
  y: number;
}

export type Edge = "n" | "ne" | "e" | "se" | "s" | "sw" | "w" | "nw";

const clamp = (value: number, least: number, most: number) => Math.max(least, Math.min(value, most));

/** The player's size for a width: the page keeps its shape, and all of it stays in the chat. */
export function sized(width: number, ratio: number, room: Box): Box {
  const highest = Math.max(1, room.height - 2 * GAP - BARS);
  const widest = Math.max(1, Math.min(room.width - 2 * GAP, highest * ratio));
  const least = Math.min(widest, Math.max(LEAST.width, LEAST.height * ratio));
  const wide = clamp(width, least, widest);
  return { width: Math.round(wide), height: Math.round(wide / ratio + BARS) };
}

/** Inside the chat, a gap away from its edges. */
export const held = (at: { x: number; y: number }, size: Box, room: Box) => ({
  x: Math.round(clamp(at.x, GAP, Math.max(GAP, room.width - GAP - size.width))),
  y: Math.round(clamp(at.y, GAP, Math.max(GAP, room.height - GAP - size.height))),
});

/** Where it is; at first in the upper corner at the end, as large as a small picture. */
export function placed(now: { width: number | null; at: { x: number; y: number } | null }, ratio: number, room: Box): Frame {
  const size = sized(now.width ?? Math.min(START, START * ratio), ratio, room);
  return { ...size, ...held(now.at ?? { x: room.width, y: GAP }, size, room) };
}

/** Dragging an edge or a corner: the opposite ones stay where they are. */
export function resized(start: Frame, edge: Edge, by: { x: number; y: number }, ratio: number, room: Box): Frame {
  const [north, south, east, west] = ["n", "s", "e", "w"].map((side) => edge.includes(side)) as [boolean, boolean, boolean, boolean];
  const right = start.x + start.width;
  const bottom = start.y + start.height;
  const wide = start.width + (east ? by.x : west ? -by.x : 0);
  const high = start.height + (south ? by.y : north ? -by.y : 0) - BARS;
  // On a corner, the nearest point where the page keeps its shape.
  const wanted = (east || west) && (north || south) ? (wide + high / ratio) / (1 + 1 / ratio ** 2) : east || west ? wide : high * ratio;
  const least = { x: west ? GAP : start.x, y: north ? GAP : start.y };
  const most = { x: west ? right : room.width - GAP, y: north ? bottom : room.height - GAP };
  const size = sized(Math.min(wanted, most.x - least.x, (most.y - least.y - BARS) * ratio), ratio, room);
  return { ...size, ...held({ x: west ? right - size.width : start.x, y: north ? bottom - size.height : start.y }, size, room) };
}
