# Terminal fixtures

- `*.bin`: output of real programs and of vttest, from the reference tests of alacritty_terminal
  0.26.0 (https://github.com/alacritty/alacritty, Apache-2.0).
- `screens.json`: what Ghostty's engine, which the web app uses, shows after each of them, and after
  a resize.
- `links.json`: what `packages/terminal-ghostty/src/links.ts` finds in a list of lines.

`node record.mjs <repository with the TypeScript code>` writes both JSON files.
