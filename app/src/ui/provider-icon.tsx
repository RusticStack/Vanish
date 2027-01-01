import { Image, type ImageAsset } from "nsh";
import antigravity from "./brands/antigravity.png";
import claude from "./brands/claude.svg";
import codex from "./brands/codex.svg";
import devin from "./brands/editors/devin.svg";
import grok from "./brands/grok.svg";
import { cx } from "./cx";
import type { IconSize } from "./icon";

export type ProviderName = "claude" | "codex" | "antigravity" | "devin" | "grok";

/** The names the vendors use for their programs. */
export const providerLabels: Record<ProviderName, string> = {
  claude: "Claude",
  codex: "Codex",
  antigravity: "Antigravity",
  devin: "Devin",
  grok: "Grok Build",
};

const marks: Record<ProviderName, ImageAsset> = { claude, codex, antigravity, devin, grok };
const sizes: Record<IconSize, string> = { xs: "size-3", sm: "size-3.5", md: "size-4", lg: "size-5", xl: "size-6" };

/** The provider's mark or initial, tinted for monochrome artwork. */
export function ProviderIcon(props: { provider: ProviderName; size?: IconSize; class?: string }) {
  return (
    <Image
      src={marks[props.provider]}
      class={cx("shrink-0", sizes[props.size ?? "md"], (props.provider === "codex" || props.provider === "devin" || props.provider === "grok") && "tint-foreground", props.class)}
      accessibilityElementsHidden
    />
  );
}
