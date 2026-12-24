// Cost or tokens of a stretch of time.
import { Text, View } from "nsh";
import { cx, Icon, ProviderIcon, providerLabels, tooltip } from "../../ui";
import { Breakdown } from "./breakdown";
import { Swatch, UsageChart } from "./chart";
import type { UsageByProvider, UsageReport } from "./data";
import { allTokens, CostShares, Metric, SpeedShares, TokenShares, unfinished } from "./parts";
import { dollars, percent, plural, tokens } from "./words";

function Provider(props: { row: UsageByProvider; report: UsageReport; metric: "cost" | "tokens" }) {
  const money = () => props.metric === "cost";
  // Its first figures are still to come.
  const waits = () => props.row.growing && props.row.tokens === 0;
  const share = () => {
    const all = money() ? props.report.totals.cost : allTokens(props.report.totals.tokens);
    return percent(all > 0 ? (money() ? props.row.cost : props.row.tokens) / all : 0);
  };
  const detail = () => (money() ? `${share()} of cost · ${tokens(props.row.tokens)} tokens` : `${share()} of tokens · ${dollars(props.row.cost)}`);
  return (
    <View class="gap-1">
      <View class="flex-row items-center gap-2">
        <Swatch provider={props.row.provider} />
        <ProviderIcon provider={props.row.provider} />
        <Text class="text-sm text-foreground">{providerLabels[props.row.provider]}</Text>
        <Text class={cx("min-w-0 flex-1 truncate text-2xs text-muted-foreground tabular-nums", unfinished(props.row.growing))}>{waits() ? "" : plural(props.row.sessions, "session")}</Text>
        <Text class={cx("text-sm font-medium text-foreground tabular-nums", unfinished(props.row.growing))}>
          {waits() ? "–" : money() ? dollars(props.row.cost) : tokens(props.row.tokens)}
        </Text>
      </View>
      <Text class={cx("text-xs text-muted-foreground", unfinished(props.row.growing))}>{waits() ? "Reading its files…" : detail()}</Text>
    </View>
  );
}

export function Overview(props: { report: UsageReport; metric: "cost" | "tokens" }) {
  const money = () => props.metric === "cost";
  const totals = () => props.report.totals;
  const partial = () => props.report.partial;
  const ranked = () => [...props.report.providers].sort((a, b) => (money() ? b.cost - a.cost : b.tokens - a.tokens));
  const savings = () => (totals().savings === "unavailable" ? "Unavailable" : `${dollars(totals().saved)}${totals().savings === "partial" ? " (partial)" : ""}`);
  const unpriced = () => (totals().records > 0 ? percent(totals().unpricedRecords / totals().records) : "");
  return (
    <View class="gap-8">
      <If when={partial()}>
        <Text class="text-sm text-muted-foreground" role="status">
          Totals are partial while selected environments scan.
        </Text>
      </If>
      <View class="flex-row flex-wrap gap-6">
        <View class="min-w-64 max-w-full gap-5" style={{ flexGrow: 1, flexBasis: 256 }}>
          <View class="gap-1">
            <Text class={cx("text-4xl font-semibold text-foreground tabular-nums", unfinished(partial()))} accessibilityLabel={`${money() ? "Cost" : "Tokens"}: ${money() ? dollars(totals().cost) : tokens(allTokens(totals().tokens))}`}>
              {money() ? dollars(totals().cost) : tokens(allTokens(totals().tokens))}
            </Text>
            <View class="flex-row items-center gap-1">
              <Text class="text-xs text-muted-foreground">{`${plural(totals().sessions, "session")}${money() ? " · API estimate" : ""}`}</Text>
              <If when={money() && totals().unpricedRecords > 0}>
                <View
                  accessibilityLabel={`API estimate excludes ${unpriced()} unpriced records.`}
                  role="image"
                  tooltip={tooltip(`API estimate excludes ${unpriced()} unpriced records.`)}
                >
                  <Icon name="info" size="xs" />
                </View>
              </If>
            </View>
          </View>
          <Each of={ranked()} key={(row) => row.provider}>
            {(row) => <Provider row={row()} report={props.report} metric={props.metric} />}
          </Each>
        </View>
        <View class="min-w-96" style={{ flexGrow: 3, flexBasis: 480 }}>
          <UsageChart report={props.report} metric={props.metric} />
        </View>
      </View>
      <View class="gap-2">
        <Text class="text-sm font-medium text-foreground" role="header">
          Totals
        </Text>
        <View class="flex-row flex-wrap justify-between gap-x-6 gap-y-4 py-1">
          <Metric label="Processed tokens" value={tokens(allTokens(totals().tokens))} still={partial()} />
          <Metric label="Cached input" value={tokens(totals().tokens.cacheRead)} still={partial()} />
          <Metric label="Uncached input" value={tokens(totals().tokens.input)} still={partial()} />
          <Metric label="Output" value={tokens(totals().tokens.output)} still={partial()} />
          <Metric label="Cache savings" value={savings()} still={partial()} />
        </View>
      </View>
      <If when={allTokens(totals().tokens) > 0}>
        <View class={cx("flex-row flex-wrap gap-x-12 gap-y-8", unfinished(partial()))}>
          <If when={money()} else={<TokenShares tokens={totals().tokens} />}>
            <CostShares totals={totals()} />
            <SpeedShares totals={totals()} />
          </If>
        </View>
      </If>
      <Breakdown report={props.report} metric={props.metric} />
    </View>
  );
}
