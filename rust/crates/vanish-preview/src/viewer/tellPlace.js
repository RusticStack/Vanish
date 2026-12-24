function tellPlace(addressLimit) {
  this.stop();
  // The page has a menu of its own, or wants none.
  if (this.event && this.event.defaultPrevented) return null;
  const { element, view } = this;
  if (!element.isConnected) return null;
  const address = (url) =>
    typeof url === "string" && url.length <= addressLimit && /^(https?|mailto|tel):/i.test(url) ? url : null;
  let link = null;
  // An element named "parentNode" hides that property of its form.
  const { get: parentNode } = Object.getOwnPropertyDescriptor(Node.prototype, "parentNode");
  const above = (node) => parentNode.call(node) ?? (node.nodeType === Node.DOCUMENT_FRAGMENT_NODE ? node.host : null);
  for (let node = element; node && !link; node = above(node)) {
    if (node.localName === "a" || node.localName === "area") link = address(node.href);
  }
  const image = element.localName === "img" ? address(element.currentSrc || element.src) : null;
  let [editable, selected] = [element.isContentEditable, !view.getSelection().isCollapsed];
  if (element.localName === "input" || element.localName === "textarea") {
    // Null for an input that takes no text.
    const start = element.selectionStart;
    editable = !element.disabled && !element.readOnly && (start !== null || /^(email|number)$/.test(element.type));
    selected = element.type !== "password" && start !== element.selectionEnd;
  }
  return { link, image, editable, selected };
}
