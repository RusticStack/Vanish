# NSH 0.11.0 problems met

One entry per problem: what happens, the workaround. None of them has a repro app of its own.

1. **A listener added in a component goes with its window.** `Application.on("quit", ...)` inside the shell's component never ran in a release build: closing the window disposed the component first. Listen at module level (`src/shell/session.ts`).
2. **`openPath` is refused without a `capabilities` key** (`ERR_ACCESS_DENIED`, `capabilities.fs.read`), although an app without the key "may do everything". Seen in a headless run. The log is opened from Rust instead.
3. **`captureKeys="all"` on a view around a dialog's content** did not always get the key, depending on where the focus had landed. The intro binds keys with `keymap.bind`.
4. **A `ResizablePanelGroup` overflows the window** when its `fixed` panels and the others' `minSize` add up to more than its width; the child is then clipped. The shell works out the right panel's width itself (`Shell.tsx`).
5. **`ToastStack` takes room in the flow**, margins included: place it in an absolute view.
6. **Headless tests did not run `quit` listeners** on `app.window("main").pressClose()` or `app.quit()`. The quit path was checked in a release build.
7. **The Windows release runner has no `--background`**, so a measuring build needs `<Window activate={false}>` to leave the keyboard alone. `nsh test --target windows --headless` needs nothing.
8. **`nsh test <folder>` takes the folder for an app** ("no App.tsx"), although its help says it runs the folder's tests. Name the test file.
9. **`DiffView` gives a file header and a separator exactly one line height** (20 points here), whatever `renderFileHeader` and `renderSeparator` return. Headers of the diff panel are built to fit one line.
10. **`DiffView` leaves one empty separator row under the header of a file without shown lines** (a folded or a binary file), and calls `renderSeparator` for it. The panel uses the row: it holds the note of a file without lines, and stays blank for a folded one.
11. **A new `patch` of `DiffView` builds every header and separator again**, also of files that did not change. What a header knows (folds, whole file) is kept in Rust, not in signals of the header.
12. **`spawn` panics in a function or class that TSX calls** ("no reactive runtime: signals are used on the engine thread, while components run"), also inside `Owner::detached().run(...)`. It compiles and passes the crate's tests, and fails only in the running app. `live::keep_running` does the same work from `Live.run()`.
13. **`scrollToIndex` does not come back to a reading position inside a row that is not measured yet.** In a list made anew, `scrollToIndex({ index, viewOffset: -offset })` with an `offset` larger than `estimatedItemSize` lands that much further down: the row counts as its estimate, and the list does not follow it as it is measured, although docs/lists.md says so. The chat asks again after each measurement and shows the list once the place is right (`src/features/chat/Timeline.tsx`).
14. **A right click while a `HoverCard` shows only closes the card**, also on the card's own trigger: a `ContextMenu` around it opens at the second click. `HoverCard` has no `closeOnPressOutside` as `Popover` and `ContextMenu` have. `src/ui/hover-card.tsx` is built on `Overlay`, without `onPressOutside`.
15. **A popup without `margin` goes to the very edge of the window**, though the default is said to be 8, and `setSnapToWindowMargin(8)` changes nothing. A `Popover` 320 wide with `align="end"` on a trigger at x 220 stands at x 0, with `margin={8}` at x 8. The controls in `src/ui` pass `popupMargin`.
