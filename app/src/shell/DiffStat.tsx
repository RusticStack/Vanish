// Added and deleted lines, in the colors the setting "Diff colors" names.
import { Text, View } from "nsh";
import { cx } from "../ui";
import { setting } from "./settings";

const colors = {
  "red-green": { added: "text-success-foreground", deleted: "text-destructive-foreground" },
  "blue-orange": { added: "text-blue-400", deleted: "text-orange-400" },
};

/** The text colors of added and deleted lines. Reactive. */
export const diffColors = () => colors[setting("diffColorScheme")];

/** 950, 1.2k, 12k, 1.5m. */
export function shortCount(count: number): string {
  if (count < 1000) return String(count);
  for (const [size, unit] of [[1e9, "b"], [1e6, "m"], [1e3, "k"]] as const) {
    if (count < size) continue;
    const value = count / size;
    return `${value < 10 ? Math.floor(value * 10) / 10 : Math.floor(value)}${unit}`;
  }
  return String(count);
}

export function DiffStat(props: { added: number; deleted: number; size?: "2xs" | "xs"; class?: string }) {
  const text = () => cx("font-mono", props.size === "xs" ? "text-xs" : "text-2xs");
  return (
    <View class={cx("shrink-0 flex-row items-center gap-1.5", props.class)} accessible accessibilityLabel={`${props.added} additions, ${props.deleted} deletions`}>
      <Text class={cx(text(), props.added ? diffColors().added : "text-muted-foreground")}>{`+${shortCount(props.added)}`}</Text>
      <Text class={cx(text(), props.deleted ? diffColors().deleted : "text-muted-foreground")}>{`-${shortCount(props.deleted)}`}</Text>
    </View>
  );
}
