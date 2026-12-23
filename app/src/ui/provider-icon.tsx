import { Image, type ImageAsset } from "nsh";
import antigravity from "./brands/antigravity.png";
import claude from "./brands/claude.svg";
import codex from "./brands/codex.svg";
import { cx } from "./cx";
import type { IconSize } from "./icon";

export type ProviderName = "claude" | "codex" | "antigravity";

/** The names the vendors use for their programs. */
export const providerLabels: Record<ProviderName, string> = {
  claude: "Claude",
  codex: "Codex",
  antigravity: "Antigravity",
};

const marks: Record<ProviderName, ImageAsset> = { claude, codex, antigravity };
const sizes: Record<IconSize, string> = { xs: "size-3", sm: "size-3.5", md: "size-4", lg: "size-5", xl: "size-6" };

/** A provider's own mark. Codex's is one color and takes the text's; the others keep theirs. */
export function ProviderIcon(props: { provider: ProviderName; size?: IconSize; class?: string }) {
  return (
    <Image
      src={marks[props.provider]}
      class={cx("shrink-0", sizes[props.size ?? "md"], props.provider === "codex" && "tint-foreground", props.class)}
      accessibilityElementsHidden
    />
  );
}
