// Cost or tokens over time, a line for each provider.
import { signal, Text, View } from "nsh";
import { Area, Grid, Line, Plot, PlotAxis } from "nsh/base/plot";
import { providerLabels } from "../../ui";
import type { UsageProvider, UsageReport } from "./data";
import { dollars, scale, tokens } from "./words";

/** Codex's mark is white in this app; the others have the colors of their vendors. */
export const providerColors: Record<UsageProvider, string> = { codex: "#f5f5f5", claude: "#d97757", antigravity: "#8c7bd1" };

const HEIGHT = 224;
const fields = ["a", "b", "c"] as const;

interface Row {
  long: string;
  a: number;
  b: number;
  c: number;
}

/** A provider's color beside its name. */
export function Swatch(props: { provider: UsageProvider }) {
  return <View class="h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: providerColors[props.provider] }} />;
}

export function UsageChart(props: { report: UsageReport; metric: "cost" | "tokens" }) {
  const over = signal<number | null>(null);
  // The bubble keeps its last row while it fades away.
  const told = signal(0);
  const money = () => props.metric === "cost";
  const text = (value: number) => (money() ? dollars(value) : tokens(value));
  const rows = (): Row[] =>
    props.report.periods.map((period) => {
      const values = money() ? period.cost : period.tokens;
      return { long: period.long, a: values[0] ?? 0, b: values[1] ?? 0, c: values[2] ?? 0 };
    });
  const series = () => props.report.providers.slice(0, fields.length).map((row, index) => ({ ...row, field: fields[index]! }));
  /** The biggest first, so that no wash lies over a smaller line. */
  const drawn = () => [...series()].sort((a, b) => (money() ? b.cost - a.cost : b.tokens - a.tokens));
  const axis = () => scale(Math.max(0, ...rows().flatMap((row) => [row.a, row.b, row.c])), money() ? 0.01 : 1);
  const names = () => {
    const last = props.report.periods.length - 1;
    const wanted = Math.min(last, props.report.hourly ? 6 : 5);
    return last <= 0 ? [0] : Array.from({ length: wanted + 1 }, (_, index) => Math.round((index * last) / wanted));
  };
  const title = () => `${props.report.hourly ? "Hourly" : "Daily"} ${money() ? "cost" : "processed tokens"}`;
  const shown = () => rows()[Math.min(told(), rows().length - 1)];
  const said = (row: Row | undefined) =>
    row ? `${row.long}: ${series().map((one) => `${providerLabels[one.provider]} ${text(row[one.field])}`).join(", ")}` : undefined;
  return (
    <View class="gap-3">
      <Text class="text-sm font-medium text-foreground" role="header">
        {title()}
      </Text>
      <Plot
        data={rows()}
        yScale={{ type: "linear", domain: [0, axis().max] }}
        accessibilityLabel={`${title()}, ${props.report.window}`}
        accessibilityValue={{ text: over() === null ? undefined : said(rows()[over()!]) }}
        crossLineClass="w-px bg-muted-foreground/64"
        dotClass="size-2 rounded-full"
        tooltipPlacement="pointer"
        tooltipOffset={12}
        tooltipContent={
          <View class="min-w-44 gap-1 rounded-lg border border-border bg-popover px-2.5 py-2 shadow-lg">
            <Text class="text-xs text-muted-foreground">{shown()?.long ?? ""}</Text>
            <Each of={series()} key={(one) => one.provider}>
              {(one) => (
                <View class="flex-row items-center gap-1.5">
                  <Swatch provider={one().provider} />
                  <Text class="min-w-0 flex-1 text-xs text-muted-foreground">{providerLabels[one().provider]}</Text>
                  <Text class="pl-3 text-xs text-foreground tabular-nums">{text(shown()?.[one().field] ?? 0)}</Text>
                </View>
              )}
            </Each>
            <If when={series().length > 1}>
              <View class="flex-row items-center gap-3 border-t border-border pt-1">
                <Text class="min-w-0 flex-1 text-xs text-muted-foreground">Total</Text>
                <Text class="text-xs font-medium text-foreground tabular-nums">{text(shown() ? shown()!.a + shown()!.b + shown()!.c : 0)}</Text>
              </View>
            </If>
          </View>
        }
        onHoverChange={({ index }) => {
          over.set(index);
          if (index !== null) told.set(index);
        }}
        style={{ height: HEIGHT, marginLeft: 56, marginBottom: 20 }}
      >
        <Grid y={axis().ticks} class="stroke-border" />
        <Each of={drawn()} key={(one) => one.provider}>
          {(one) => (
            <Area
              y1={one().field}
              y0={0}
              curve="linear"
              style={{ fill: providerColors[one().provider], opacity: one().growing ? 0.05 : 0.12 }}
              hoverDotClass="hidden"
            />
          )}
        </Each>
        <Each of={drawn()} key={(one) => one.provider}>
          {(one) => (
            <Line
              y={one().field}
              curve="linear"
              style={{ stroke: providerColors[one().provider], strokeWidth: 2, opacity: one().growing ? 0.4 : 1 }}
              hoverDotStyle={{ width: 8, height: 8, borderRadius: 4, backgroundColor: providerColors[one().provider] }}
            />
          )}
        </Each>
        <PlotAxis placement="left" tickValues={axis().ticks} format={(value) => (value === 0 ? "0" : text(value))} labelClass="pr-2 text-3xs text-muted-foreground tabular-nums" />
        <PlotAxis tickValues={names()} format={(index) => props.report.periods[index]?.label ?? ""} labelClass="pt-1.5 text-3xs text-muted-foreground" />
      </Plot>
    </View>
  );
}
