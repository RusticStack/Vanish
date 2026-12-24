// Runs in our own world of a page. Each member is called with elements of that world.
({
  // The enabled text field to type into: the target, or what has the focus. Focuses it, so that
  // no key is lost or goes to the field before.
  textTarget(target, fill) {
    const editingHost = (node) => {
      let host = node;
      while (host.parentElement?.isContentEditable) host = host.parentElement;
      return host;
    };
    // Resolve labels before fill, whose input event can move focus to another field.
    if (target && fill) {
      if (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)
        return target;
      return target.closest("label")?.control ?? target;
    }
    let element = target ?? document.activeElement;
    if (target === null) {
      while (element?.shadowRoot?.activeElement) element = element.shadowRoot.activeElement;
      // The frames inside are asked themselves; an editable frame would pass as contentEditable.
      if (element && ["IFRAME", "FRAME", "FENCEDFRAME", "OBJECT", "EMBED"].includes(element.tagName))
        return null;
    }
    if (element == null) return null;
    const nonText = [
      "button",
      "checkbox",
      "color",
      "file",
      "hidden",
      "image",
      "radio",
      "range",
      "reset",
      "submit",
    ];
    const textControl =
      element.tagName === "TEXTAREA" ||
      (element.tagName === "INPUT" && !nonText.includes(element.type ?? "text"));
    if (!(textControl || element.isContentEditable)) return null;
    const host = textControl ? element : editingHost(element);
    if (host.disabled || host.readOnly) return null;
    host.focus?.();
    const active = host.getRootNode().activeElement;
    if (active == null || !(active === host || host.contains(active))) return null;
    if (textControl) return active;
    const caretScope = target ?? host;
    const selection = getSelection();
    if (
      selection &&
      (selection.rangeCount === 0 ||
        !(selection.anchorNode && caretScope.contains(selection.anchorNode)))
    ) {
      const range = document.createRange();
      range.selectNodeContents(caretScope);
      range.collapse(false);
      selection.removeAllRanges();
      selection.addRange(range);
    }
    return active;
  },

  // Fields that take a value such as 2026-01-31 only as a whole.
  takesValueOnly(field) {
    return (
      field.tagName === "INPUT" &&
      ["color", "date", "datetime-local", "month", "range", "time", "week"].includes(field.type)
    );
  },

  // Chromium can redirect a key between keydown and beforeinput. On blur, block that edit in the
  // page and tell the sender.
  guardTyping(target, timeout) {
    // fill selects the requested subtree, but the editing host receives focus.
    let field = target;
    if (field.isContentEditable && field.tagName !== "INPUT" && field.tagName !== "TEXTAREA") {
      while (field.parentElement?.isContentEditable) field = field.parentElement;
    }
    const events = new AbortController();
    const signal = AbortSignal.any([events.signal, AbortSignal.timeout(timeout)]);
    const lost = Promise.withResolvers();
    let blocked = false;
    let blurred = false;
    const editable = () => !blurred && !field.disabled && !field.readOnly;
    const preventRedirect = (event) => {
      if (!event.isTrusted || editable()) return;
      blocked = true;
      event.preventDefault();
      event.stopImmediatePropagation();
      lost.resolve();
    };
    const options = { capture: true, signal };
    // Only watch for edits once fill has focused the target. Other inputs may still be in use
    // while the field is waited for.
    const arm = () => {
      addEventListener("keydown", preventRedirect, options);
      // A keydown that removes the field drops its character without a beforeinput.
      addEventListener("keypress", preventRedirect, options);
      addEventListener("beforeinput", preventRedirect, options);
      field.addEventListener(
        "blur",
        () => {
          blurred = true;
          lost.resolve();
        },
        { ...options, once: true },
      );
    };
    const focused = () => field.getRootNode().activeElement === field;
    if (focused()) arm();
    else field.addEventListener("focus", arm, { ...options, once: true });
    signal.addEventListener("abort", () => lost.resolve(), { once: true });
    return {
      lost: () => lost.promise,
      ready: () => !blocked && !signal.aborted && editable() && focused(),
      stop: () => {
        events.abort();
        return blocked;
      },
    };
  },

  activeTag() {
    return document.activeElement?.tagName ?? null;
  },

  saveFocus() {
    const selection = getSelection();
    return {
      element: document.activeElement,
      range: selection && selection.rangeCount > 0 ? selection.getRangeAt(0).cloneRange() : null,
      restore() {
        this.element?.focus?.();
        const selection = getSelection();
        if (this.range === null || selection === null) return;
        selection.removeAllRanges();
        selection.addRange(this.range);
      },
    };
  },

  // Whether the frame's element had to be focused.
  focusFrame(element) {
    if (element.ownerDocument.activeElement === element) return false;
    element.focus?.();
    return true;
  },
})
