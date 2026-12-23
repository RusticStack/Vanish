import { cleanup, signal } from "nsh";

// How many text fields hold the focus: the shortcut engine's `editableFocus`.
const fields = signal(0);

/** Whether a text field has the keyboard focus. */
export const editableFocus = () => fields() > 0;

/** Spread onto a text field, an editor or a terminal so shortcuts know it is being typed in. */
export function trackEditable() {
  let held = false;
  const release = () => {
    if (!held) return;
    held = false;
    fields.update((n) => n - 1);
  };
  cleanup(release);
  return {
    onFocus: () => {
      if (held) return;
      held = true;
      fields.update((n) => n + 1);
    },
    onBlur: release,
  };
}
