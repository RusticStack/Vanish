// Marks what a viewer looks for in this frame. The page's elements stay as they are: the marks are
// highlights over its text, and a style sheet of ours gives them their colors.
function find(query, limit) {
  const nothing = { count: 0, now: null, first: null, more: false };
  const before = globalThis.vanishFind;
  CSS.highlights.delete("vanish-find");
  CSS.highlights.delete("vanish-find-now");
  if (query === "") {
    if (before) document.adoptedStyleSheets = document.adoptedStyleSheets.filter((sheet) => sheet !== before.sheet);
    globalThis.vanishFind = undefined;
    return nothing;
  }

  // An element named "childNodes" hides that property of its form.
  const reader = (type, name) => {
    const { get } = Object.getOwnPropertyDescriptor(type.prototype, name);
    return (node) => get.call(node);
  };
  const [nodeType, childNodes, parentNode] = ["nodeType", "childNodes", "parentNode"].map((name) => reader(Node, name));
  const shadowRoot = reader(Element, "shadowRoot");

  // Case, accents and what has no width make no difference.
  const fold = (text) =>
    text
      .normalize("NFD")
      .replace(/[\p{M}\u00ad\u200b-\u200d\u2060\ufeff]+/gu, "")
      .toLowerCase()
      .replace(/\s/g, " ");

  const NODES = 200_000;
  const texts = [];
  const nodes = [];
  let length = 0;
  let ended = true;
  const add = (text) => {
    texts.push(text);
    length += text.length;
    ended = text === "\n";
  };
  // Text of two blocks is never one match.
  const line = () => ended || add("\n");
  const read = (node) => {
    const { data } = node;
    let [folded, starts, ends] = ["", null, null];
    if (/^[\x00-\x7f]*$/.test(data)) folded = data.toLowerCase().replace(/\s/g, " ");
    else {
      // Folded text can be shorter or longer: each of its units knows its place.
      [starts, ends] = [[], []];
      let at = 0;
      for (const character of data) {
        const part = fold(character);
        const next = at + character.length;
        if (part === "" && ends.length > 0) ends[ends.length - 1] = next;
        for (let unit = 0; unit < part.length; unit += 1) {
          starts.push(at);
          ends.push(next);
        }
        folded += part;
        at = next;
      }
    }
    if (folded === "") return;
    nodes.push({ node, at: length, starts, ends });
    add(folded);
  };

  let seen = 0;
  const waiting = [document.documentElement];
  while (waiting.length > 0 && seen < NODES) {
    const node = waiting.pop();
    if (node === null) {
      line();
      continue;
    }
    seen += 1;
    const type = nodeType(node);
    if (type === Node.TEXT_NODE) read(node);
    if (type !== Node.ELEMENT_NODE) continue;
    const { display } = getComputedStyle(node);
    if (display === "none") continue;
    if (display !== "inline" && display !== "contents") {
      line();
      waiting.push(null);
    }
    const given = node instanceof HTMLSlotElement ? node.assignedNodes() : [];
    const children = given.length > 0 ? given : childNodes(shadowRoot(node) ?? node);
    for (const child of Array.from(children).reverse()) waiting.push(child);
  }

  // Letter by letter like the text: the end of a word can change how a whole one is folded.
  const words = Array.from(query, fold).join("").split(/ +/);
  if (words.every((word) => word === "")) return nothing;
  const pattern = new RegExp(words.map((word) => word.replace(/[\\^$.*+?()[\]{}|/-]/g, "\\$&")).join(" +"), "g");
  let piece = 0;
  const place = (index) => {
    while (nodes[piece + 1]?.at <= index) piece += 1;
    const { node, at, starts, ends } = nodes[piece];
    const unit = index - at;
    return { node, from: starts ? starts[unit] : unit, to: ends ? ends[unit] : unit + 1 };
  };
  const shown = (range) => {
    const parent = parentNode(range.startContainer);
    const element = parent instanceof ShadowRoot ? parent.host : parent;
    return Element.prototype.checkVisibility.call(element, { visibilityProperty: true }) && range.getClientRects().length > 0;
  };
  const ranges = [];
  let more = seen === NODES;
  for (const match of texts.join("").matchAll(pattern)) {
    if (ranges.length === limit) {
      more = true;
      break;
    }
    const start = place(match.index);
    const end = place(match.index + match[0].length - 1);
    const range = new Range();
    range.setStart(start.node, start.from);
    range.setEnd(end.node, end.to);
    // Ends in two trees make no range.
    if (range.startContainer === start.node && shown(range)) ranges.push(range);
  }

  let sheet = before?.sheet;
  if (!sheet) {
    sheet = new CSSStyleSheet();
    sheet.replaceSync("::highlight(vanish-find) { background-color: #ffe27a; color: #1c1917 } ::highlight(vanish-find-now) { background-color: #ff9632; color: #1c1917 }");
  }
  if (!document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  CSS.highlights.set("vanish-find", new Highlight(...ranges));
  globalThis.vanishFind = { sheet, ranges, start: before?.start };

  const at = (test) => {
    const index = ranges.findIndex(test);
    return index < 0 ? null : index;
  };
  const old = before?.start;
  return {
    count: ranges.length,
    now: old ? at((range) => range.startContainer === old.node && range.startOffset === old.offset) : null,
    first: at((range) => range.getBoundingClientRect().bottom > 0),
    more,
  };
}
