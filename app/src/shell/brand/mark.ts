// The Vanish mark (confirmed by the user): its shape, its colors and the geometry the
// intro breaks it apart with. `scripts/icon.mjs` reads the object below as JSON to
// make the app icon, so keep it JSON.
export const mark = {
  "width": 28,
  "height": 32,
  "stroke": 6,
  "path": "M3 3 L14 29 L18.87 17.49",
  "dots": [[22.03, 10.03, 2.7], [24.68, 3.77, 1.7]],
  "color": "#e0613a",
  "hot": "#ffe2ad",
  "paper": "#f3f1ee",
  "tile": ["#ea6f47", "#c94f2a"],
  "draw": {
    "left": [3, 3],
    "foot": [14, 29],
    "right": [25, 3],
    "solid": 12.5,
    "pieces": [
      [16.2, 2.9, false, 0.5, -1.2],
      [20.6, 2.7, true, 0, 0],
      [23.2, 2.4, false, 3.4, -2.6],
      [25.4, 2.2, false, 5.6, -0.8],
      [27.4, 1.7, true, 0, 0],
      [28.2, 2.4, false, 4.2, -5.4],
      [28.2, 1.5, false, 7.4, -6.4]
    ]
  }
} as const;
