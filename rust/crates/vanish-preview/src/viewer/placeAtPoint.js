function placeAtPoint(x, y) {
  let [doc, element] = [document, null];
  while (true) {
    element = doc.elementFromPoint(x, y);
    while (element && element.shadowRoot) {
      const inner = element.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === element) break;
      element = inner;
    }
    const frame = element && /^I?FRAME$/.test(element.tagName) ? element.contentDocument : null;
    // Without a document it belongs to another site.
    if (!frame) break;
    const box = element.getBoundingClientRect();
    [x, y] = [x - box.left - element.clientLeft, y - box.top - element.clientTop];
    doc = frame;
  }
  const view = doc.defaultView;
  if (!element || !view) return null;
  const state = { element, view, event: null };
  const hear = (event) => {
    state.event = event;
  };
  view.addEventListener("contextmenu", hear, true);
  state.stop = () => view.removeEventListener("contextmenu", hear, true);
  return state;
}
