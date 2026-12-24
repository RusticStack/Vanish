// Runs in the same closure as Playwright's injected script, in a world of its own in each frame.
// The functions are what Playwright's server side passes to that script (Apache-2.0, 1.64.1).

let nextToken = 0;
const tokens = new Map();

const isFrameMark = (part) => part.name === "internal:control" && part.body === "enter-frame";

const failure = (error) => ({
  error: error instanceof Error ? error.message : String(error),
});

return {
  // Splits a selector at its frames, as splitSelectorByFrame does.
  parse(text) {
    let selector;
    try {
      selector = injected.parseSelector(text);
    } catch (error) {
      return failure(error);
    }
    const nested = [];
    visitAllSelectorParts(selector, (part, inside) => {
      if (inside && isFrameMark(part)) nested.push(part);
    });
    if (nested.length)
      return failure(`Frame locators are not allowed inside composite locators, while querying "${asLocator("javascript", text)}"`);
    if (selector.parts.some((part) => part.name === "internal:control" && part.body === "any-frame"))
      return failure("frameLocator() without a selector is not supported");
    const chunks = [];
    let chunk = { parts: [] };
    let start = 0;
    for (let i = 0; i < selector.parts.length; ++i) {
      const part = selector.parts[i];
      if (isFrameMark(part)) {
        if (!chunk.parts.length) return failure("Selector cannot start with entering frame, select the iframe first");
        chunks.push(chunk);
        chunk = { parts: [] };
        start = i + 1;
        continue;
      }
      if (selector.capture === i) chunk.capture = i - start;
      chunk.parts.push(part);
    }
    if (!chunk.parts.length)
      return failure(`Selector cannot end with entering frame, while parsing selector ${text}`);
    chunks.push(chunk);
    if (typeof selector.capture === "number" && typeof chunk.capture !== "number")
      return failure("Can not capture the selector before diving into the frame. Only use * after the last frame has been selected");
    return {
      locator: asLocator("javascript", text),
      chunks: chunks.map((parsed) => {
        let main = false;
        visitAllSelectorParts(parsed, (part) => {
          if (part.name === "_react" || part.name === "_vue") main = true;
        });
        const [first] = parsed.parts;
        return {
          parsed,
          main,
          text: stringifySelector(parsed),
          ref: first.name === "aria-ref" ? first.body : undefined,
        };
      }),
    };
  },

  query(parsed, strict) {
    const elements = injected.querySelectorAll(parsed, document);
    injected.checkDeprecatedSelectorUsage(parsed, elements);
    if (strict && elements.length > 1) throw injected.strictModeViolationError(parsed, elements);
    return elements;
  },

  count(parsed) {
    return this.query(parsed, false).length;
  },

  // Keeps the first match for take(), so that asking and fetching it are one step for the page.
  find(parsed, strict, mark) {
    const elements = this.query(parsed, strict);
    if (mark) injected.markTargetElements(new Set(elements));
    const element = elements[0];
    if (!element) return null;
    const token = ++nextToken;
    tokens.set(token, element);
    return { token, log: `  locator resolved to ${injected.previewNode(element)}` };
  },

  take(token) {
    const element = tokens.get(token);
    tokens.delete(token);
    return element;
  },

  frames(parsed, strict, text) {
    const elements = this.query(parsed, strict);
    for (const element of elements) {
      if (element.nodeName !== "IFRAME" && element.nodeName !== "FRAME")
        throw injected.createStacklessError(`Selector "${text}" resolved to ${injected.previewNode(element)}, <iframe> was expected`);
    }
    const element = elements[0];
    if (!element) return null;
    const token = ++nextToken;
    tokens.set(token, element);
    return { token, visible: injected.utils.isElementVisible(element) };
  },

  states(node, states, frameVisible) {
    return injected.checkElementStates(node, states, frameVisible);
  },

  connected(node) {
    return node.isConnected;
  },

  mark(node) {
    if (node.nodeType === 1) injected.markTargetElements(new Set([node]));
  },

  scrollIntoView(node, options) {
    if (node.nodeType === 1) node.scrollIntoView({ ...options, behavior: "instant" });
    return "done";
  },

  viewport() {
    return { width: innerWidth, height: innerHeight };
  },

  frameStyle(iframe) {
    return injected.describeIFrameStyle(iframe);
  },

  hits(node, point) {
    return injected.expectHitTarget(point, node);
  },

  intercept(node, action, point, trial) {
    const result = injected.setupHitTargetInterceptor(node, action, point ?? undefined, trial);
    return {
      refusal: () => (typeof result === "string" ? result : null),
      stop: () => (typeof result === "string" ? "done" : result.stop()),
    };
  },

  options(node) {
    return node.tagName === "SELECT"
      ? Array.from(node.options, ({ value, label }) => ({ value, label }))
      : null;
  },

  async select(node, options, frameVisible) {
    const refused = await injected.checkElementStates(node, ["visible", "enabled"], frameVisible);
    return refused ?? injected.selectOptions(node, options);
  },

  async fill(node, value, frameVisible) {
    const refused = await injected.checkElementStates(node, ["visible", "enabled", "editable"], frameVisible);
    return refused ?? injected.fill(node, value);
  },

  focus(node, resetSelection) {
    return injected.focusNode(node, resetSelection);
  },

  fileInput(node, multiple) {
    const element = injected.retarget(node, "follow-label");
    if (!element) return undefined;
    if (element.tagName !== "INPUT") throw injected.createStacklessError("Node is not an HTMLInputElement");
    if (multiple && !element.multiple && !element.webkitdirectory)
      throw injected.createStacklessError("Non-multiple file input can only accept single file");
    if (element.webkitdirectory)
      throw injected.createStacklessError("[webkitdirectory] input requires passing a path to a directory");
    return element;
  },

  snapshot(parsed) {
    const [element] = injected.querySelectorAll(parsed, document);
    return element ? injected.ariaSnapshotJSON(element, { mode: "ai", boxes: true }) : null;
  },

  yaml(json) {
    return renderAriaSnapshotAsYaml(json);
  },

  // Notes whether the next mouse move starts a drag, as Playwright's setupDragListeners does.
  watchDrag() {
    let started = Promise.resolve(false);
    let dragEvent = null;
    const onDrag = (event) => (dragEvent = event);
    const onMove = () => {
      started = new Promise((resolve) => {
        addEventListener("dragstart", onDrag, { once: true, capture: true });
        setTimeout(() => resolve(dragEvent ? !dragEvent.defaultPrevented : false), 0);
      });
    };
    addEventListener("mousemove", onMove, { once: true, capture: true });
    this.dragEnd = async () => {
      const value = await started;
      removeEventListener("mousemove", onMove, { capture: true });
      removeEventListener("dragstart", onDrag, { capture: true });
      this.dragEnd = undefined;
      return value;
    };
  },

  async dragStarted() {
    return (await this.dragEnd?.()) ?? false;
  },

  isFrame(node) {
    return node.nodeName === "IFRAME" || node.nodeName === "FRAME";
  },

  scrollBy(node, x, y) {
    (node ?? globalThis).scrollBy(x, y);
  },

  includesText(text) {
    return (document.body?.innerText ?? "").includes(text);
  },

  title() {
    return document.title;
  },
};
