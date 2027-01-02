# Vanish design

Dark only, English only. Controls live in `src/ui` and nowhere else; screens lay them out and do not restyle them.

## Color

Tokens are in `theme.json`: charcoal and rust, the colors of the logo. **Settings → Appearance → Colors** has a second palette, pure black and blue; `theme-black.json` holds only the tokens in which it differs, so a new color of the first needs a look at the second. Use the token, never a hex value.

Rust is the action color and close to red, amber and Claude's orange: `destructive` leans to rose, `warning` to yellow, and `info` and links stay blue.

| Use | Tokens |
| --- | --- |
| App background and text | `background`, `foreground`, `muted-foreground` |
| Raised and floating surfaces | `card`, `popover` (+ `-foreground`), `message-surface`, `code` |
| Quiet fills and hover | `muted`, `secondary`, `accent` |
| Lines and fields | `border`, `input`, `ring` |
| The one action color | `primary`, `primary-foreground` |
| State | `destructive`, `warning`, `success`, `info` (each with `-foreground` for text on the dark background) |
| Sidebar | `sidebar`, `sidebar-foreground`, `sidebar-muted-foreground`, `sidebar-hover`, `sidebar-active`, `sidebar-selected`, `sidebar-border`, `sidebar-label` |
| Overlays | `backdrop`, `scrollbar-thumb` (+ `-hover`) |
| Terminal and charts | `terminal-cursor`, `terminal-selection`, `chart-1`..`chart-5` |

State is never color alone: an icon, a label or a shape goes with it.

## Type

Inter (400, 500, 600, 700; bundled in `assets/fonts`), Consolas with platform fallbacks for code.

| Class | Points | Use |
| --- | --- | --- |
| `text-3xs` / `text-2xs` | 10 / 11 | counts and tags only |
| `text-xs` | 12 | metadata, help, section headings (medium) |
| `text-sm` | 14 | the body of the app: rows, buttons (medium), fields |
| `text-base` | 16 | chat prose where the reader asks for it, small titles |
| `text-lg` | 18 | dialog titles (semibold) |

One line in a list truncates (`numberOfLines={1}`); prose wraps. Chat prose is at most 46rem (`max-w-184`) wide.

## Space and density

A 4 point grid. Inside a control 4 to 8; between rows 0 to 2; between groups 12 to 16; page padding 16 to 24.

| Thing | Size |
| --- | --- |
| Title bar | 40 |
| Sidebar | 304, 208 to what leaves the main area 640 |
| Thread panel | 280 beside the chat when the conversation can keep 600. Otherwise it opens from the title bar. |
| Right panel | 540, 360 to 70% of the row; an overlay sheet below 980 window width |
| Terminal drawer | 280, at least 180 |
| Controls | 24 (xs), 28 (sm, compact), 32 (default), 36 (lg), 40 (xl) |
| Rows | 28 compact, 32 default, 40 table header |
| Icons | 12, 14, 16 (default), 20, 24 |
| Scrollbar | 6 |
| Window | 1100 x 780, at least 640 x 480 |

Controls use minimum heights, so larger text grows them.

## Shape and depth

Radius: 4 (checkbox, kbd), 6 (rows, small buttons), 8 (buttons, fields, menus), 16 (cards, dialogs, settings groups). Borders are 1 point. Only floating surfaces cast a shadow (`shadow-popup`, `shadow-dialog`).

## Motion

| What | Time |
| --- | --- |
| Press (scale .97), tooltip | 100 to 120 ms |
| Popups, menus, switches | 150 ms (fade and a 4 point rise) |
| Dialogs, toasts | 200 ms |
| Sheets and panels | NSH's own slide, about 240 ms |

The composer adds one: a request of an agent fades in over 150 ms, without travel, because the text under it must not move twice. The field, chips, waiting messages, notices and the suggestion list change at once.

A scheduled move uses the same menus, destination dialog and buttons as an idle move. Stopping adds the standard confirmation dialog. On the phone they use the usual sheets. A change to the move notice replaces its text in place, including when a machine reconnects.

The files and diff panels add none: tabs, folds, the tree, the find bar and a changed diff appear at once, because their lines must not move under the pointer. Their dialogs, menus and tooltips move like all others.

The browser adds three, all of opacity and at most 4 points of travel: the agent's pointer fades out 0.7 s after it rested (150 ms), the zoom shows for 1.5 s after a change (200 ms), and the line under the address moves only while a page loads. The console under the page opens and fills at once, because its lines must not move under the pointer. The page itself, the floating player and what is dragged follow the pointer at once, without a spring: the picture under them comes from a server and would lag behind twice.

The devices add none: the screen, its floating frame (the same as the browser's, `src/shell/floating.tsx`), the tools beside it and the boxes of its elements appear and change at once, since the device moves by itself and a second motion over it would blur what it does.

Git in the thread panel adds none either: its rows and counts change at once, in rows of a fixed height. While an action runs, the row's icon is the spinner and its text says the step and the time; the time is the one thing that changes by itself, once a second.

The settings add one: the row that a search led to is tinted and fades back over 300 ms, or at once under reduced motion. Rows, lists and what a server measures change in place, without travel.

The phone moves only what a finger or a page moves:

| What | How |
| --- | --- |
| A page opens or goes back | Android's own slide of `NavStack`; back follows the finger |
| Try a sample workspace, Exit sample | The usual button press, then Android opens or closes the activity. Its sample strip stays still above the page header. |
| A sheet (menus, choices, dialogs) | NSH's slide from the bottom; it follows a finger down |
| A row swiped to settle or snooze | follows the finger, then springs back (stiffness 320, damping 32) or leaves in 160 ms with one light tap |
| Rows after settling, pinning or moving | slide to their places in 180 ms, as on the desktop |
| Tabs, the chat above the keyboard, waiting messages, notices | change at once |

Under reduced motion a swiped row jumps to its place and rows do not slide. While the app is hidden nothing is drawn at all.

Nothing repaints all the time: skeletons are still, and the only loop is the spinner, mounted only while work runs. Under reduced motion (`motion-reduce:`) there is no scale, travel or spin; fades stay.

The project list and the agent line above the composer use the same motion on both platforms.

| What | How |
| --- | --- |
| Selecting a chat, expanding a worktree, filtering or opening history | Change rows in place. The selected mark stays still. Only an explicit pin, move or settle uses the 180 ms row slide, skipped under reduced motion. |
| A reply finishes, a session releases, or the host goes offline | Replace the mark and words in place, without a countdown, pulse or fade. A finished reply keeps its check after reading. |
| Inspecting a session or releasing it | Use the usual button feedback, menu or phone sheet. Reduced motion removes travel and scale. The chat and draft stay put. |

## States

Every control has: rest, hover (`accent` or a 10% darker fill), pressed (scale .97), keyboard focus (2 point `ring`), selected or checked, disabled (64% opacity), and where it applies loading (spinner, no press) and invalid (destructive border and a line saying why).

Every area has four states: loading (skeletons in the shape of the content), empty (`EmptyState`: what is missing and the next step), error (what failed, in words, and a retry), and content.

## Phone

One project, two shells: `src/shell/phone` lays the same features out as pages on a stack. A screen whose smaller side has 600 points or more shows the desktop's panes instead, with the phone's controls.

- `onPhone()` and `phone("classes")` make a control as large as a finger: 48 points for buttons, fields and rows, 40 for the steps inside a chat, whose rows are as wide as the screen. `onePage()` asks for pages instead of panes.
- What floats beside a control on the desktop (menu, popover, select, dialog) is a sheet from the bottom, at most 640 wide, that ends above the keyboard. It is the same `ui` control.
- A right click is a long press, and every long press has a second way: a button, or the page's menu.
- Hover never carries meaning alone: what a pointer uncovers is always there on a phone.
- Back closes the top sheet, ends a selection or goes to the page before, and leaves the app from the list of chats.
- Text keeps the desktop's sizes; titles of pages are 18 points.

## Keyboard and names

Every action works by keyboard. Icon-only buttons carry `accessibilityLabel` and a `hint` with their shortcut. Dialogs return focus to what opened them. Escape closes the top layer only.

## Logo

The mark, the word and the start animation live in `src/shell/brand` (shape and colors in `mark.ts`). Rust `#e0613a`, hot `#ffe2ad`, paper `#f3f1ee` on `#161616`, only inside the logo and the app icon. The theme's rust is a little darker, so that white text can be read on it. The first start plays RusticStack and then Vanish (5.6 s, any key or click skips). On later starts the mark stays for at most 0.35 s. It goes away as soon as the user begins interacting or any chats or projects are ready, and the app handles the very first input. With reduced motion the first start shows the finished picture and later starts show nothing.

## Limits

- Zoom changes text size only (NSH has no window zoom), so spacing keeps its points.
- Scroll bars are drawn by NSH at 6 points and show while scrolling.
- Files: the path over a file shows its folders without a menu for the deeper ones; one tab at a time is selected; results of a content search have no syntax colors; HTML shows its source and a button for the preview browser; a file over 100 MB shows its start; Mermaid diagrams are drawn by another program than Mermaid's own, so their layout differs.
- Diffs: file headers are one line high; a changed image opens in the files panel instead of inside the diff; a commit's short id is copied, not linked.
