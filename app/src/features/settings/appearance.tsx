// Text size, contrast, widths and fonts. The app is always dark.
import { setting } from "../../shell/api";
import { FontRow } from "./fonts";
import { CataloguePage, type CustomRows } from "./page";

const text = "The quick brown fox jumps over the lazy dog. 0123456789";
const code = "const total = items.reduce((sum, item) => sum + item.price, 0); // 0O 1lI";

const custom: CustomRows = {
  "interface-font": (entry) => <FontRow entry={entry} family="fontFamilySans" fallback="Inter" sample={text} />,
  "prompt-font": (entry) => (
    <FontRow entry={entry} family="fontFamilyComposer" fallback="the interface font" size={{ key: "fontSizePrompt", min: 12, max: 20 }} sample={text} />
  ),
  "code-font": (entry) => <FontRow entry={entry} family="fontFamilyCode" fallback="Consolas" monospace size={{ key: "fontSizeCode", min: 10, max: 18 }} sample={code} />,
  "terminal-font": (entry) => (
    <FontRow entry={entry} family="fontFamilyTerminal" fallback="the code font" monospace size={{ key: "fontSizeTerminal", min: 8, max: 20 }} sample={"C:/work/harbor-api> npm test"} />
  ),
};

const separate = new Set(["prompt-font", "terminal-font"]);

export const AppearancePage = () => (
  <CataloguePage page="appearance" custom={custom} hidden={(entry) => separate.has(entry.id) && !setting("separateFonts")} />
);
