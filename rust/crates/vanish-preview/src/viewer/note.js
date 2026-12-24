// Marks what a note is about over the page: elements, regions and drawings. The server says where
// the pointer is, so that the page hears of none of it. Calls that change something return the marks.
function pageNote() {
  const NAME = "data-vanish-note";
  const COLOR = "#2563eb";
  const HTML = "http://www.w3.org/1999/xhtml";
  const SVG = "http://www.w3.org/2000/svg";
  const MOST_IN_REGION = 20;
  const HTML_LENGTH = 500;
  const STYLES = ["font-family", "font-size", "font-weight", "line-height", "color", "background-color", "opacity", "border-radius", "border-color", "border-width", "padding", "margin", "gap"];

  const make = (css, parent) => {
    const node = document.createElementNS(HTML, "div");
    node.style.cssText = css;
    parent?.append(node);
    return node;
  };
  const host = make("position:fixed;inset:0;width:auto;height:auto;margin:0;border:0;padding:0;overflow:visible;background:transparent;pointer-events:none;z-index:2147483647");
  host.setAttribute(NAME, "");
  host.setAttribute("dir", "ltr");
  host.setAttribute("popover", "manual");
  const root = host.attachShadow({ mode: "closed" });
  // The page may give every popover a backdrop.
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(`[${NAME}]::backdrop { display: none !important; }`);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];

  const box = (fill) =>
    make(`position:fixed;left:0;top:0;box-sizing:border-box;display:none;border:2px solid ${COLOR};border-radius:3px;background:color-mix(in srgb, ${COLOR} ${fill}%, transparent)`, root);
  const drawing = document.createElementNS(SVG, "svg");
  drawing.style.cssText = "position:fixed;inset:0;width:100%;height:100%;overflow:visible";
  root.append(drawing);
  const hoverBox = box(10);
  const dragBox = box(10);

  let tool = "select";
  let hover = null;
  let drag = null;
  let ended = false;
  let serial = 0;
  const id = (kind) => `${kind}_${(serial += 1)}`;
  // By element: its id, box, label, last place, and its own style before the first change.
  const selected = new Map();
  const regions = [];
  const strokes = [];
  const changes = new Map();

  const between = (from, to) => ({ x: Math.min(from.x, to.x), y: Math.min(from.y, to.y), width: Math.abs(to.x - from.x), height: Math.abs(to.y - from.y) });
  const place = (node, rect) => {
    const seen = rect.width > 0 && rect.height > 0;
    node.style.display = seen ? "block" : "none";
    if (!seen) return;
    node.style.transform = `translate(${rect.x}px, ${rect.y}px)`;
    node.style.width = `${rect.width}px`;
    node.style.height = `${rect.height}px`;
  };

  const ours = (element) => element === host;
  // ShadowRoot.elementsFromPoint also lists the host and the rest of the page.
  const pick = (scope, x, y) => {
    for (const element of scope.elementsFromPoint(x, y)) {
      if (!scope.contains(element) || ours(element) || element === document.documentElement || element === document.body) continue;
      return (element.shadowRoot && pick(element.shadowRoot, x, y)) ?? element;
    }
    return null;
  };

  // Boxes of the top layer are laid out against the window, so nothing above them clips them.
  const onTop = (element) => element.matches(":popover-open, :modal, :fullscreen");
  const seenRect = (element) => {
    const rect = element.getBoundingClientRect();
    let left = Math.max(0, rect.left);
    let top = Math.max(0, rect.top);
    let right = Math.min(document.documentElement.clientWidth, rect.right);
    let bottom = Math.min(document.documentElement.clientHeight, rect.bottom);
    if (getComputedStyle(element).position !== "fixed" && !onTop(element)) {
      for (let outer = element.parentElement; outer && outer !== document.body && outer !== document.documentElement; outer = outer.parentElement) {
        const style = getComputedStyle(outer);
        if (style.display !== "contents") {
          const bounds = outer.getBoundingClientRect();
          const x = bounds.left + outer.clientLeft;
          const y = bounds.top + outer.clientTop;
          if (style.overflowX !== "visible") {
            left = Math.max(left, x);
            right = Math.min(right, x + outer.clientWidth);
          }
          if (style.overflowY !== "visible") {
            top = Math.max(top, y);
            bottom = Math.min(bottom, y + outer.clientHeight);
          }
        }
        if (onTop(outer)) break;
      }
    }
    return { x: left, y: top, width: Math.max(0, right - left), height: Math.max(0, bottom - top) };
  };
  const rectOf = (element) => {
    const { left, top, width, height } = element.getBoundingClientRect();
    return { x: left, y: top, width, height };
  };

  const describe = (element) => {
    const classes = typeof element.className === "string" ? element.className.trim().split(/\s+/).filter(Boolean).slice(0, 2) : [];
    return [element.tagName.toLowerCase(), element.id && `#${element.id}`, ...classes.map((name) => `.${name}`)].join("").slice(0, 200);
  };

  const paintSelected = (element, mark) => {
    if (element.isConnected) mark.rect = rectOf(element);
    const rect = element.isConnected ? seenRect(element) : { x: 0, y: 0, width: 0, height: 0 };
    place(mark.box, rect);
    const seen = rect.width > 0 && rect.height > 0;
    mark.label.style.display = seen ? "block" : "none";
    if (seen) mark.label.style.transform = `translate(${Math.max(4, rect.x)}px, ${Math.max(4, rect.y - 22)}px)`;
  };
  const paintHover = () => {
    const element = hover && tool === "select" ? pick(document, hover.x, hover.y) : null;
    place(hoverBox, element ? seenRect(element) : { x: 0, y: 0, width: 0, height: 0 });
  };
  const paint = () => {
    for (const [element, mark] of selected) paintSelected(element, mark);
    paintHover();
  };
  const moved = () => {
    // The last place of an element that is gone means nothing after a scroll.
    for (const [element, mark] of selected) if (!element.isConnected) mark.rect = { x: 0, y: 0, width: 0, height: 0 };
    paint();
  };
  // Whatever the page puts into the top layer after it would cover it.
  const raise = () => {
    if (ended) return;
    if (!host.isConnected) document.documentElement.append(host);
    if (host.matches(":popover-open")) host.hidePopover();
    host.showPopover();
  };
  const toggled = (event) => {
    if (event.target !== host) raise();
  };

  const longhands = (property) => {
    const style = make("").style;
    style.setProperty(property, "initial");
    return style.length > 0 ? Array.from(style) : [property];
  };
  // A shorthand reads back empty when only some of its parts are set, so every declaration that
  // touches a changed one is written again.
  const restore = (element, mark) => {
    if (mark.css === null) return;
    const before = make("").style;
    before.cssText = mark.css;
    const edited = new Set(Array.from(mark.edited).flatMap(longhands));
    for (const property of edited) element.style.removeProperty(property);
    for (const [, property] of before.cssText.matchAll(/(?:^|;\s*)(-?-?[a-z][\w-]*):/gi)) {
      const value = before.getPropertyValue(property);
      if (value && longhands(property).some((part) => edited.has(part))) element.style.setProperty(property, value, before.getPropertyPriority(property));
    }
  };

  const add = (element) => {
    if (selected.has(element)) return;
    const label = make(`position:fixed;left:0;top:0;max-width:280px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis;padding:2px 6px;border-radius:4px;background:${COLOR};color:#fff;font:600 12px/16px system-ui, sans-serif`, root);
    label.textContent = describe(element);
    const mark = { id: id("element"), box: box(10), label, rect: rectOf(element), css: null, edited: new Set() };
    selected.set(element, mark);
    paintSelected(element, mark);
  };
  const remove = (element) => {
    const mark = selected.get(element);
    restore(element, mark);
    selected.delete(element);
    mark.box.remove();
    mark.label.remove();
    for (const [key, change] of changes) if (change.targetId === mark.id) changes.delete(key);
  };

  const inside = ({ x, y }, rect) => x >= rect.x && x <= rect.x + rect.width && y >= rect.y && y <= rect.y + rect.height;
  const erase = (at) => {
    const element = Array.from(selected.keys()).findLast((element) => inside(at, rectOf(element)));
    if (element) return remove(element);
    for (const list of [regions, strokes]) {
      const index = list.findIndex((mark) => inside(at, mark.rect));
      if (index >= 0) {
        list.splice(index, 1)[0].node.remove();
        return;
      }
    }
  };

  const addInside = (rect) => {
    const found = Array.from(document.querySelectorAll("body *"))
      .filter((element) => !ours(element))
      .map((element) => ({ element, rect: rectOf(element) }))
      .filter(({ element, rect: own }) => {
        const middle = { x: own.x + own.width / 2, y: own.y + own.height / 2 };
        const whole = element.children.length === 0 || element.matches("button, a, [role=button]");
        return whole && own.width >= 2 && own.height >= 2 && inside(middle, rect);
      })
      .sort((a, b) => a.rect.width * a.rect.height - b.rect.width * b.rect.height)
      .slice(0, MOST_IN_REGION);
    for (const { element } of found) add(element);
    return found.length;
  };

  // A curve through the middles of the points.
  const extend = (stroke, point) => {
    const last = stroke.points.at(-1);
    if (stroke.points.length > 1) stroke.path += ` Q ${last.x} ${last.y} ${(last.x + point.x) / 2} ${(last.y + point.y) / 2}`;
    stroke.points.push(point);
    stroke.node.setAttribute("d", `${stroke.path} L ${point.x} ${point.y}`);
  };
  const strokeRect = ({ points }) => {
    const xs = points.map((point) => point.x);
    const ys = points.map((point) => point.y);
    const around = 7;
    const left = Math.min(...xs) - around;
    const top = Math.min(...ys) - around;
    return { x: left, y: top, width: Math.max(...xs) + around - left, height: Math.max(...ys) + around - top };
  };

  const styleOf = (element) => {
    const computed = getComputedStyle(element);
    const rect = element.getBoundingClientRect();
    const style = Object.fromEntries(STYLES.map((property) => [property, computed.getPropertyValue(property).slice(0, 200)]));
    return { ...style, width: `${Math.round(rect.width)}px`, height: `${Math.round(rect.height)}px` };
  };
  const marks = () => {
    const first = selected.keys().next().value;
    return { marks: { elements: selected.size, regions: regions.length, strokes: strokes.length, first: first ? describe(first) : null, style: first?.isConnected ? styleOf(first) : {} } };
  };
  const same = { marks: null };

  window.addEventListener("scroll", moved, { capture: true, passive: true });
  window.addEventListener("resize", moved, { passive: true });
  window.addEventListener("toggle", toggled, true);
  const resized = new ResizeObserver(paint);
  resized.observe(document.documentElement);
  raise();

  return {
    use(next) {
      tool = next;
      drag?.node?.remove();
      drag = null;
      dragBox.style.display = "none";
      paintHover();
      return marks();
    },
    move(x, y) {
      hover = { x, y };
      if (!host.matches(":popover-open")) raise();
      if (!drag) paintHover();
      else if (tool === "region") place(dragBox, between(drag, hover));
      else extend(drag, hover);
      return same;
    },
    down(x, y, additive) {
      const at = { x, y };
      if (tool === "select") {
        const element = pick(document, x, y);
        if (!element) return same;
        if (selected.has(element)) remove(element);
        else {
          if (!additive) for (const other of Array.from(selected.keys())) remove(other);
          add(element);
        }
        return marks();
      }
      if (tool === "erase") {
        erase(at);
        return marks();
      }
      if (tool === "region") {
        drag = at;
        return same;
      }
      const node = document.createElementNS(SVG, "path");
      for (const [name, value] of Object.entries({ fill: "none", stroke: COLOR, "stroke-width": "4", "stroke-linecap": "round", "stroke-linejoin": "round" })) node.setAttribute(name, value);
      drawing.append(node);
      drag = { node, points: [at], path: `M ${x} ${y}` };
      return same;
    },
    up(x, y) {
      const done = drag;
      drag = null;
      if (!done) return same;
      if (tool === "region") {
        dragBox.style.display = "none";
        const rect = between(done, { x, y });
        if (rect.width < 3 || rect.height < 3) return same;
        if (addInside(rect) === 0) {
          const node = box(6);
          place(node, rect);
          regions.push({ node, rect });
        }
      } else if (done.points.length > 1) strokes.push({ node: done.node, rect: strokeRect(done) });
      else done.node.remove();
      return marks();
    },
    style(property, value) {
      for (const [element, mark] of selected) {
        if (!element.style) continue;
        mark.css ??= element.style.cssText;
        // Without a kind of line a border has no width.
        for (const [name, wanted] of property === "border-width" ? [["border-style", "solid"], [property, value]] : [[property, value]]) {
          mark.edited.add(name);
          const key = `${mark.id}:${name}`;
          const previousValue = changes.get(key)?.previousValue ?? getComputedStyle(element).getPropertyValue(name).trim();
          element.style.setProperty(name, wanted, "important");
          changes.set(key, { targetId: mark.id, property: name, previousValue, value: wanted });
        }
        paintSelected(element, mark);
      }
      return marks();
    },
    // What the note says. The marks stay for the picture; what only follows the pointer goes.
    finish() {
      hover = null;
      paint();
      const rects = [...Array.from(selected.values(), (mark) => mark.rect), ...regions.map((mark) => mark.rect), ...strokes.map((mark) => mark.rect)];
      const around = 20;
      const left = Math.min(...rects.map((rect) => rect.x)) - around;
      const top = Math.min(...rects.map((rect) => rect.y)) - around;
      const right = Math.max(...rects.map((rect) => rect.x + rect.width)) + around;
      const bottom = Math.max(...rects.map((rect) => rect.y + rect.height)) + around;
      const seen = rects.some((rect) => rect.width + rect.height > 0 && rect.x < innerWidth && rect.y < innerHeight && rect.x + rect.width >= 0 && rect.y + rect.height >= 0);
      return {
        pageUrl: location.href,
        pageTitle: document.title,
        elements: Array.from(selected, ([element, mark]) => ({ id: mark.id, tag: element.tagName.toLowerCase(), html: element.outerHTML.slice(0, HTML_LENGTH) })),
        changes: Array.from(changes.values()),
        regions: regions.length,
        strokes: strokes.length,
        area: seen ? { x: left, y: top, width: right - left, height: bottom - top } : null,
      };
    },
    element: (index) => Array.from(selected.keys())[index] ?? null,
    // The part of a picture of the window that shows the marks.
    async cut(encoded, area) {
      const bytes = Uint8Array.from(atob(encoded), (letter) => letter.charCodeAt(0));
      const bitmap = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
      const scale = bitmap.width / innerWidth;
      const left = Math.max(0, Math.floor(area.x * scale));
      const top = Math.max(0, Math.floor(area.y * scale));
      const width = Math.min(bitmap.width, Math.ceil((area.x + area.width) * scale)) - left;
      const height = Math.min(bitmap.height, Math.ceil((area.y + area.height) * scale)) - top;
      if (width <= 0 || height <= 0) return null;
      const canvas = document.createElementNS(HTML, "canvas");
      canvas.width = width;
      canvas.height = height;
      canvas.getContext("2d").drawImage(bitmap, -left, -top);
      bitmap.close();
      return canvas.toDataURL("image/png").slice("data:image/png;base64,".length);
    },
    end() {
      if (ended) return;
      ended = true;
      for (const [element, mark] of selected) restore(element, mark);
      window.removeEventListener("scroll", moved, true);
      window.removeEventListener("resize", moved);
      window.removeEventListener("toggle", toggled, true);
      resized.disconnect();
      document.adoptedStyleSheets = document.adoptedStyleSheets.filter((other) => other !== sheet);
      host.remove();
    },
  };
}
