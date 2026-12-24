// The facts shortcuts' "when" expressions ask about. Whoever owns a fact provides it,
// and a fact about a focused thing is true only while that thing is focused.
import { signal } from "nsh";
import { editableFocus } from "../../ui";
import { scopedRegistry } from "../scoped";

export type KeyContext =
  | "terminalFocus"
  | "terminalOpen"
  | "previewFocus"
  | "previewOpen"
  | "composerFocus"
  | "composerEmpty"
  | "composerRequiresModifier"
  | "turnRunning"
  | "draftThreadRoute"
  | "rightPanelOpen"
  | "modelPickerOpen"
  | "usagePageOpen";

const registry = scopedRegistry<() => boolean>();

const fixed: Record<string, boolean> = { isDesktop: true, isMac: false, isWeb: false };

/** Provides a fact until the returned function runs or the providing component goes away. */
export function provideKeyContext(name: KeyContext, value: () => boolean, live?: () => boolean) {
  return registry.add([[name, value]], live);
}

/** Whether a fact holds now; unknown names are false. Reactive. */
export function keyContext(name: string): boolean {
  if (name in fixed) return fixed[name]!;
  if (name === "editableFocus") return editableFocus();
  return registry.pick(name)?.() ?? false;
}

/**
 * Tracks whether the focus is inside a view: spread the handlers onto it, then
 * `provideKeyContext("terminalFocus", area.focused)`.
 */
export function focusWithin() {
  const focused = signal(false);
  return { focused, handlers: { onFocusIn: () => focused.set(true), onFocusOut: () => focused.set(false) } };
}
