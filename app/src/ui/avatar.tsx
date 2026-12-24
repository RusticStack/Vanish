import { Text, View, type ImageAsset } from "nsh";
import { Avatar as Base } from "nsh/base";
import { cx } from "./cx";
import { Icon, type IconName } from "./icon";
import { icons } from "./icons";

const sizes = { xs: "size-4", sm: "size-5", md: "size-6", lg: "size-8", xl: "size-10" };
const letters = { xs: "text-3xs", sm: "text-3xs", md: "text-2xs", lg: "text-xs", xl: "text-sm" };

/** A person or account: the picture, or initials while there is none. */
export function Avatar(props: { name: string; src?: string | ImageAsset; size?: keyof typeof sizes; class?: string }) {
  const size = () => props.size ?? "md";
  return (
    <Base
      src={props.src}
      name={props.name}
      class={cx("shrink-0 overflow-hidden rounded-full", sizes[size()], props.class)}
      imageClass="rounded-full"
      fallbackClass={cx("items-center justify-center rounded-full bg-input font-medium text-foreground", letters[size()])}
    />
  );
}

const hues = ["bg-info/24", "bg-success/24", "bg-warning/24", "bg-destructive/24", "bg-primary/32", "bg-input"];

/** Up to two letters naming a project: the initials of its first two words. */
export function monogram(name: string) {
  const words = name.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const first = Array.from(words[0] ?? "?")[0] ?? "?";
  const second = words.length > 1 ? (Array.from(words[1]!)[0] ?? "") : (Array.from(words[0] ?? "")[1] ?? "");
  return (first + second).toUpperCase();
}

/** What someone chose for a project: a symbol, an emoji or letters. */
export interface ProjectMark {
  kind: "lucide" | "emoji" | "monogram";
  value: string;
  color?: string | null;
}

const markColors: Record<string, { text: string; tint: string; back: string }> = {
  gray: { text: "text-gray-400", tint: "tint-gray-400", back: "bg-gray-400/16" },
  red: { text: "text-red-400", tint: "tint-red-400", back: "bg-red-400/16" },
  orange: { text: "text-orange-400", tint: "tint-orange-400", back: "bg-orange-400/16" },
  amber: { text: "text-amber-400", tint: "tint-amber-400", back: "bg-amber-400/16" },
  yellow: { text: "text-yellow-400", tint: "tint-yellow-400", back: "bg-yellow-400/16" },
  lime: { text: "text-lime-400", tint: "tint-lime-400", back: "bg-lime-400/16" },
  green: { text: "text-green-400", tint: "tint-green-400", back: "bg-green-400/16" },
  emerald: { text: "text-emerald-400", tint: "tint-emerald-400", back: "bg-emerald-400/16" },
  teal: { text: "text-teal-400", tint: "tint-teal-400", back: "bg-teal-400/16" },
  cyan: { text: "text-cyan-400", tint: "tint-cyan-400", back: "bg-cyan-400/16" },
  sky: { text: "text-sky-400", tint: "tint-sky-400", back: "bg-sky-400/16" },
  blue: { text: "text-blue-400", tint: "tint-blue-400", back: "bg-blue-400/16" },
  indigo: { text: "text-indigo-400", tint: "tint-indigo-400", back: "bg-indigo-400/16" },
  violet: { text: "text-violet-400", tint: "tint-violet-400", back: "bg-violet-400/16" },
  purple: { text: "text-purple-400", tint: "tint-purple-400", back: "bg-purple-400/16" },
  fuchsia: { text: "text-fuchsia-400", tint: "tint-fuchsia-400", back: "bg-fuchsia-400/16" },
  pink: { text: "text-pink-400", tint: "tint-pink-400", back: "bg-pink-400/16" },
  rose: { text: "text-rose-400", tint: "tint-rose-400", back: "bg-rose-400/16" },
};

/** The colors a project's mark can have, in the order they are offered. */
export const projectColors = Object.keys(markColors);

/** The quiet color behind a mark, for what belongs to it. */
export const markBackground = (mark: ProjectMark | null | undefined) => markColors[mark?.color ?? ""]?.back;

const isIcon = (name: string): name is IconName => name in icons;

/** A project's mark: its own picture or icon, else its letters on a color of its name. */
export function ProjectIcon(props: { name: string; src?: string | ImageAsset; mark?: ProjectMark | null; icon?: IconName; size?: keyof typeof sizes; class?: string; onFailed?: () => void }) {
  const size = () => props.size ?? "sm";
  const color = () => (props.mark && props.mark.kind !== "emoji" ? markColors[props.mark.color ?? ""] : undefined);
  /** A symbol this app does not have shows the letters in its color. */
  const symbol = (): IconName | undefined => (props.mark?.kind === "lucide" && isIcon(props.mark.value) ? props.mark.value : props.icon);
  const hue = () => {
    let sum = 0;
    for (let index = 0; index < props.name.length; index++) sum = (sum * 31 + props.name.charCodeAt(index)) >>> 0;
    return hues[sum % hues.length]!;
  };
  const letterMark = () => (
    <View class={cx("shrink-0 items-center justify-center rounded", sizes[size()], color()?.back ?? (props.mark?.kind === "emoji" ? "" : hue()), props.class)} accessibilityElementsHidden>
      <If
        when={symbol()}
        else={<Text class={cx("font-semibold", color()?.text ?? "text-foreground", letters[size()])}>{props.mark && props.mark.kind !== "lucide" ? props.mark.value : monogram(props.name)}</Text>}
      >
        <Icon name={symbol()!} size={size() === "lg" || size() === "xl" ? "md" : "xs"} tone="foreground" class={color()?.tint} />
      </If>
    </View>
  );
  return (
    <If when={props.src} else={letterMark()}>
      <Base
        src={props.src}
        name={props.name}
        accessibilityLabel=""
        class={cx("shrink-0", sizes[size()], props.class)}
        imageClass="rounded object-contain"
        fallback={letterMark()}
        onStatusChange={(event) => event.status === "error" && props.onFailed?.()}
      />
    </If>
  );
}
