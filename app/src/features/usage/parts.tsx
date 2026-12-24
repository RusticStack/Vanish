// Small pieces the overview and a model's dialog share.
import { Text, View, type JSX } from "nsh";
import { cx, tooltip } from "../../ui";
import type { UsageTokens, UsageTotals } from "./data";
import { dollars, percent, tokens } from "./words";

/** Figures of a server that still reads its files look unfinished. */
export const unfinished = (still: boolean) => (still ? "opacity-40" : "");

export function Metric(props: { label: string; value: string; large?: boolean; still?: boolean }) {
  return (
    <View class="min-w-0 gap-0.5" role="group" accessibilityLabel={`${props.label}: ${props.value}`}>
      <Text class="text-xs text-muted-foreground">{props.label}</Text>
      <Text class={cx("font-medium text-foreground tabular-nums", props.large ? "text-2xl" : "text-base", unfinished(props.still === true))}>{props.value}</Text>
    </View>
  );
}

export interface Segment {
  label: string;
  value: number;
  color: string;
}

// Shades of the text color: the parts of one whole, named in the legend.
const shades = { cacheRead: "#404040", other: "#5c5c5c", input: "#7b7b7b", cacheWrite: "#9e9e9e", output: "#f5f5f5" };

/** What a whole is made of. The legend has every figure, so the bar itself is only for the eye. */
export function ShareBar(props: { label: string; segments: readonly Segment[]; format: (value: number) => string; aside?: JSX.Element }) {
  const parts = () => props.segments.filter((segment) => segment.value > 0);
  const total = () => parts().reduce((sum, segment) => sum + segment.value, 0);
  const share = (segment: Segment) => percent(segment.value / total());
  return (
    <If when={total() > 0}>
      <View class="min-w-72 flex-1 gap-2.5">
        <View class="flex-row items-baseline justify-between gap-3">
          <Text class="text-sm font-medium text-foreground" role="header">
            {props.label}
          </Text>
          {props.aside}
        </View>
        <View class="h-2 flex-row gap-0.5 overflow-hidden rounded-full" accessibilityElementsHidden>
          <Each of={parts()} key={(segment) => segment.label}>
            {(segment) => (
              <View
                class="h-2 min-w-1 rounded-xs"
                style={{ flexGrow: segment().value / total(), flexBasis: 0, backgroundColor: segment().color }}
                tooltip={tooltip(`${segment().label} · ${props.format(segment().value)} · ${share(segment())}`)}
              />
            )}
          </Each>
        </View>
        <View class="flex-row flex-wrap gap-x-4 gap-y-1" role="list" accessibilityLabel={props.label}>
          <Each of={parts()} key={(segment) => segment.label}>
            {(segment) => (
              <View class="flex-row items-center gap-1.5" accessibilityLabel={`${segment().label} ${props.format(segment().value)}, ${share(segment())}`}>
                <View class="size-2 rounded-xs" style={{ backgroundColor: segment().color }} />
                <Text class="text-xs text-muted-foreground">{segment().label}</Text>
                <Text class="text-xs text-foreground tabular-nums">{props.format(segment().value)}</Text>
              </View>
            )}
          </Each>
        </View>
      </View>
    </If>
  );
}

const byToken = (used: UsageTokens): Segment[] => {
  const thinking = Math.min(used.thinking, used.output);
  return [
    { label: "Input", value: used.input, color: shades.input },
    { label: "Cache read", value: used.cacheRead, color: shades.cacheRead },
    { label: "Cache write", value: used.cacheWrite, color: shades.cacheWrite },
    { label: "Thinking", value: thinking, color: shades.other },
    { label: thinking > 0 ? "Other output" : "Output", value: used.output - thinking, color: shades.output },
  ];
};

export const TokenShares = (props: { tokens: UsageTokens }) => <ShareBar label="Tokens by type" segments={byToken(props.tokens)} format={tokens} />;

export function CostShares(props: { totals: UsageTotals }) {
  const totals = () => props.totals;
  return (
    <ShareBar
      label="Cost by type"
      format={dollars}
      segments={[
        { label: "Input", value: totals().costInput, color: shades.input },
        { label: "Cache read", value: totals().costCacheRead, color: shades.cacheRead },
        { label: "Cache write", value: totals().costCacheWrite, color: shades.cacheWrite },
        { label: "Output", value: totals().costOutput, color: shades.output },
        // Less than a cent is only rounding.
        { label: "Other", value: totals().costOther >= 0.005 ? totals().costOther : 0, color: shades.other },
      ]}
    />
  );
}

/** What the faster speeds cost. Nothing while only the standard one was used. */
export function SpeedShares(props: { totals: UsageTotals }) {
  const totals = () => props.totals;
  return (
    <If when={totals().costFast + totals().costUltrafast > 0}>
      <ShareBar
        label="Cost by speed"
        format={dollars}
        segments={[
          { label: "Standard", value: totals().costStandard, color: "#4a4a4a" },
          { label: "Fast", value: totals().costFast, color: "#9e9e9e" },
          { label: "Ultrafast", value: totals().costUltrafast, color: "#f5f5f5" },
        ]}
        aside={
          <Text class="text-xs text-muted-foreground">
            Premium <Text class="text-foreground tabular-nums">{dollars(totals().premium)}</Text>
          </Text>
        }
      />
    </If>
  );
}

export const allTokens = (used: UsageTokens) => used.input + used.cacheRead + used.cacheWrite + used.output;
