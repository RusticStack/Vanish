import { cleanup, keymap } from "nsh";

/** Keys that work while the focus is inside a view, also in a text field: spread the handlers onto it. */
export function focusKeys(keys: Record<string, () => void>, options: { repeat?: boolean } = {}) {
  let unbind: (() => void) | null = null;
  const release = () => {
    unbind?.();
    unbind = null;
  };
  cleanup(release);
  return {
    onFocusIn: () => {
      unbind ??= keymap.bind(keys, { when: "always", overFocused: true, repeat: options.repeat });
    },
    onFocusOut: release,
  };
}
