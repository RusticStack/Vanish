// Where a page of a size of its own is drawn in the space there is.
import type { BrowserSize } from "vanish-native";
import { fitPageSize, type Box } from "../../shell/api";

/** How large a page is drawn: as it is, or smaller so that all of it can be seen. */
export function drawn(size: Box, zoom: number, space: Box): Box & { scale: number } {
  const scale = Math.max(0.01, Math.min(1, space.width / (size.width * zoom), space.height / (size.height * zoom)));
  return { width: size.width * zoom * scale, height: size.height * zoom * scale, scale };
}

/** The size of a page that fills this space, to start changing it from. */
export const filling = (space: Box, zoom: number): Box => fitPageSize(space.width / zoom, space.height / zoom);

export const sameSize = (a: BrowserSize | null | undefined, b: BrowserSize | null | undefined) =>
  a?.width === b?.width && a?.height === b?.height && (a?.device ?? null) === (b?.device ?? null);
