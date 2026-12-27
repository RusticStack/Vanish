import type { ListRef, ViewRef } from "nsh";

/** Shows a row of a list, scrolling only as far as it has to. `row` is missing while the list has not made it. */
export async function scrollToNearest(list: ListRef, index: number, row: ViewRef | undefined) {
  const [place, box] = await Promise.all([row?.measure() ?? null, list.measure()]);
  if (!place || !box) return list.scrollToIndex({ index, animated: false, viewPosition: 0.5 });
  const top = place.pagePosition.y - box.pagePosition.y;
  if (top < 0) list.scrollToIndex({ index, animated: false });
  else if (top + place.bounds.size.height > box.bounds.size.height) list.scrollToIndex({ index, animated: false, viewPosition: 1 });
}
