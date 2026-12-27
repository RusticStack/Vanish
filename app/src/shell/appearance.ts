// Colors, contrast and fonts: the app's theme with what the user changed laid over it.
import { computed, effect, setTheme, type Theme } from "nsh";
import blackTheme from "../../theme-black.json";
import theme from "../../theme.json";
import { setting } from "./settings";

/** How wide the rows of a chat and its composer get, by the setting. */
export const chatWidths = { comfortable: "max-w-184", wide: "max-w-[1152px]", full: "max-w-none" } as const;

/** The same in points. */
export const chatColumn = () => ({ comfortable: 736, wide: 1152, full: Infinity })[setting("chatWidth")];

type Rgba = [r: number, g: number, b: number, a: number];

const WHITE: Rgba = [255, 255, 255, 1];

function parse(hex: string): Rgba {
  const channel = (at: number) => parseInt(hex.slice(at, at + 2), 16);
  return [channel(1), channel(3), channel(5), hex.length > 7 ? channel(7) / 255 : 1];
}

const write = ([r, g, b, a]: Rgba) => `#${[r, g, b, a * 255].map((value) => Math.round(value).toString(16).padStart(2, "0")).join("")}`;

/** `from` with `amount` (0 to 1) of `to` in it, as CSS `color-mix` in sRGB. */
function mix(from: Rgba, to: Rgba, amount: number): Rgba {
  const alpha = from[3] * (1 - amount) + to[3] * amount;
  if (alpha === 0) return [0, 0, 0, 0];
  const channel = (at: 0 | 1 | 2) => (from[at] * from[3] * (1 - amount) + to[at] * to[3] * amount) / alpha;
  return [channel(0), channel(1), channel(2), alpha];
}

const TEXT = [
  "foreground", "card-foreground", "popover-foreground", "secondary-foreground", "accent-foreground", "muted-foreground",
  "sidebar-foreground", "sidebar-accent-foreground", "sidebar-muted-foreground", "sidebar-label",
] as const;
const LINES = ["border", "input", "accent", "sidebar-border", "sidebar-hover", "sidebar-active", "sidebar-selected"] as const;

const black = { ...theme.cssVars.dark, ...blackTheme.cssVars.dark };

/** The colors of the chosen palette, at full contrast. Reactive. */
export const paletteColors = () => (setting("palette") === "black" ? black : theme.cssVars.dark);

/** The colors at `percent` contrast: below 100 they fade into the background, above it text turns white. */
function contrastColors(dark: Record<string, string>, percent: number): Record<string, string> {
  const background = parse(dark.background!);
  const fade = 1 - Math.min(percent, 100) / 100;
  const boost = Math.max(percent - 100, 0) / 100;
  const colors: Record<string, string> = {};
  for (const name of TEXT) colors[name] = write(mix(mix(parse(dark[name]!), background, fade), WHITE, boost));
  for (const name of LINES) {
    const [r, g, b, a] = parse(dark[name]!);
    colors[name] = write(mix([r, g, b, a * (1 - fade)], parse(dark.foreground!), boost / 4));
  }
  return colors;
}

const family = (name: string, fallback: string) => (name ? `'${name.replaceAll("'", "")}', ${fallback}` : fallback);

/** Applies the colors, the contrast and the fonts while the caller lives. */
export function useAppearance() {
  const contrast = computed(() => setting("appearanceContrast"));
  const sans = computed(() => setting("fontFamilySans"));
  const mono = computed(() => setting("fontFamilyCode"));
  effect(() => {
    const colors = paletteColors();
    if (colors === theme.cssVars.dark && contrast() === 100 && !sans() && !mono()) {
      setTheme(null);
      return;
    }
    const fonts = theme.cssVars.theme;
    setTheme({
      cssVars: {
        theme: { ...fonts, "font-sans": family(sans(), fonts["font-sans"]), "font-mono": family(mono(), fonts["font-mono"]) },
        dark: { ...colors, ...contrastColors(colors, contrast()) },
      },
    } as Theme);
  });
}

interface TextFont {
  /** Unset: the font of what is around it. */
  fontFamily?: string;
  fontSize: number;
}

/** The font of the box prompts are written in. Reactive, as the next two. */
export const promptFont = (): TextFont => ({
  fontFamily: (setting("separateFonts") && setting("fontFamilyComposer")) || undefined,
  fontSize: setting("fontSizePrompt"),
});

/** The font of code blocks, diffs and file previews. */
export const codeFont = (): TextFont => ({ fontFamily: setting("fontFamilyCode") || undefined, fontSize: setting("fontSizeCode") });

/** The terminal's font: the code font unless the fonts are separate. */
export const terminalFont = (): TextFont =>
  setting("separateFonts") ? { fontFamily: setting("fontFamilyTerminal") || undefined, fontSize: setting("fontSizeTerminal") } : codeFont();
