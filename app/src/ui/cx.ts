/** Joins class names, leaving out what is off. */
export const cx = (...parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(" ");

/** The ring every control shows when the keyboard moved the focus to it. */
export const focusRing = "focus-visible:ring-2 focus-visible:ring-ring";

/** The same for controls filled with the color of the ring: a gap keeps the two apart. */
export const focusRingApart = "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";

/** The press feedback of controls that look like buttons. */
export const press = "transition duration-100 active:scale-[0.97] motion-reduce:transition-none motion-reduce:active:scale-100";

/** What a menu or list becomes on a phone: a sheet at the bottom, clear of the system's bar. */
export const popupSheet = "mx-auto w-full max-w-160 max-h-[80%] rounded-t-2xl border-t border-border bg-popover px-2 pb-[calc(env(safe-area-inset-bottom)+12px)] text-popover-foreground";
export const sheetGrabber = "mx-auto my-2.5 h-1 w-9 rounded-full bg-muted-foreground/40";

/** The surface of everything that floats over the app. */
export const popupSurface = "rounded-lg border border-border bg-popover text-popover-foreground shadow-popup";

/** What popups keep from the edges of the window: without it NSH lets them touch these, whatever `setSnapToWindowMargin` says. */
export const popupMargin = 8;

/** How popups come and go: 180 ms in, fade and a 4 px rise. */
export const popupTransition = "transition duration-150 motion-reduce:transition-none";
export const popupFrom = "opacity-0 translate-y-1";
