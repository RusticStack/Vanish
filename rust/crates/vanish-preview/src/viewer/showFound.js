// Marks one of the found texts as the one the viewer is at. Tells where it is in its element. With
// null the viewer is in another frame.
function showFound(index) {
  const found = globalThis.vanishFind;
  if (!found) return null;
  found.start = null;
  const range = found.ranges[index];
  if (!range) return null;
  const node = range.startContainer;
  found.start = { node, offset: range.startOffset };
  found.element = node.parentElement ?? node.parentNode.host;
  const now = new Highlight(range);
  now.priority = 1;
  CSS.highlights.set("vanish-find-now", now);
  const text = range.getBoundingClientRect();
  const element = Element.prototype.getBoundingClientRect.call(found.element);
  return { x: text.x - element.x, y: text.y - element.y, width: text.width, height: text.height };
}
