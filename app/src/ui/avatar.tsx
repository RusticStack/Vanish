import { Text, View, type ImageAsset } from "nsh";
import { Avatar as Base } from "nsh/base";
import { cx } from "./cx";
import { Icon, type IconName } from "./icon";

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

/** A project's mark: its own picture or icon, else its letters on a color of its name. */
export function ProjectIcon(props: { name: string; src?: string | ImageAsset; icon?: IconName; size?: keyof typeof sizes; class?: string }) {
  const size = () => props.size ?? "sm";
  const hue = () => {
    let sum = 0;
    for (let index = 0; index < props.name.length; index++) sum = (sum * 31 + props.name.charCodeAt(index)) >>> 0;
    return hues[sum % hues.length]!;
  };
  return (
    <If
      when={props.src}
      else={
        <View class={cx("shrink-0 items-center justify-center rounded", sizes[size()], hue(), props.class)} accessibilityElementsHidden>
          {props.icon ? (
            <Icon name={props.icon} size="xs" tone="foreground" />
          ) : (
            <Text class={cx("font-semibold text-foreground", letters[size()])}>{monogram(props.name)}</Text>
          )}
        </View>
      }
    >
      <Base src={props.src} name={props.name} class={cx("shrink-0 overflow-hidden rounded", sizes[size()], props.class)} />
    </If>
  );
}
