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

const dialogs = signal(0);

/** Whether a dialog covers the window: Escape is then for that dialog alone. */
export const dialogOpen = () => dialogs() > 0;

/** In the content of a dialog that is not built on those of `ui`. */
export function CoversWindow() {
  dialogs.update((n) => n + 1);
  cleanup(() => dialogs.update((n) => n - 1));
  return null;
}
