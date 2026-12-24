// The marks on a picture, in its pixels.
export interface Spot {
  x: number;
  y: number;
}

export interface Size {
  width: number;
  height: number;
}

export type Mark =
  | { kind: "pen" | "arrow"; color: string; width: number; points: readonly Spot[]; path: string }
  | { kind: "text"; color: string; at: Spot; size: number; text: string };

const at = (spot: Spot) => `${Math.round(spot.x * 10) / 10} ${Math.round(spot.y * 10) / 10}`;
const between = (one: Spot, other: Spot): Spot => ({ x: (one.x + other.x) / 2, y: (one.y + other.y) / 2 });

/** A smooth line through the middles between the points. */
export function strokePath(points: readonly Spot[]): string {
  const [first, ...rest] = points;
  if (!first) return "";
  // A line of no length is a dot with round ends.
  if (rest.length === 0) return `M ${at(first)} L ${at({ x: first.x + 0.1, y: first.y })}`;
  const curves = rest.slice(0, -1).map((point, index) => `Q ${at(point)} ${at(between(point, rest[index + 1]!))}`);
  return [`M ${at(first)}`, ...curves, `L ${at(rest.at(-1)!)}`].join(" ");
}

export function arrowPath(from: Spot, to: Spot, width: number): string {
  const length = Math.hypot(to.x - from.x, to.y - from.y);
  const angle = Math.atan2(to.y - from.y, to.x - from.x);
  const head = Math.min(width * 4.5, length * 0.65);
  const side = (turn: number): Spot => ({ x: to.x - head * Math.cos(angle + turn), y: to.y - head * Math.sin(angle + turn) });
  return `M ${at(from)} L ${at(to)} M ${at(side(-Math.PI / 7))} L ${at(to)} L ${at(side(Math.PI / 7))}`;
}

function distance(spot: Spot, from: Spot, to: Spot): number {
  const [x, y] = [to.x - from.x, to.y - from.y];
  const along = Math.max(0, Math.min(1, ((spot.x - from.x) * x + (spot.y - from.y) * y) / (x * x + y * y || 1)));
  return Math.hypot(spot.x - from.x - along * x, spot.y - from.y - along * y);
}

/** Whether a press at `spot` means the mark. `near` is how far beside a line still counts. */
export function hits(mark: Mark, spot: Spot, near: number): boolean {
  if (mark.kind === "text") {
    // As wide as letters are at most: a press beside a short word still finds it.
    const width = mark.text.length * mark.size * 0.62;
    return spot.x >= mark.at.x - near && spot.x <= mark.at.x + width + near && spot.y >= mark.at.y - near && spot.y <= mark.at.y + mark.size * 1.3 + near;
  }
  const { points } = mark;
  return points.some((point, index) => distance(spot, points[Math.max(0, index - 1)]!, point) <= mark.width / 2 + near);
}
