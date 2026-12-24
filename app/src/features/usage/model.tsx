// One model alone: what it cost, when, and what for.
import { batch, computed, Text, View } from "nsh";
import { Button, Dialog, ProviderIcon, providerLabels, ScrollArea } from "../../ui";
import { UsageChart } from "./chart";
import type { UsageByModel, UsageReport, UsageSource } from "./data";
import { allTokens, CostShares, Metric, SpeedShares, TokenShares } from "./parts";
import { openModel, openPrices } from "./state";
import { dollars, percent, tokens } from "./words";

function Details(props: { row: UsageByModel; report: UsageReport; metric: "cost" | "tokens" }) {
  const unknown = () => props.row.cost === null || props.row.cost === undefined;
  const all = () => allTokens(props.row.tokens);
  const priced = () => all() - props.row.unpricedTokens;
  const read = () => props.row.tokens.input + props.row.tokens.cacheRead + props.row.tokens.cacheWrite;
  return (
    <View class="gap-8">
      <View class="flex-row flex-wrap justify-between gap-x-6 gap-y-4">
        <Metric large label="Cost" value={unknown() ? "Unpriced" : dollars(props.row.cost ?? 0)} />
        <Metric large label="Tokens" value={tokens(all())} />
        <If when={!unknown() && priced() > 0}>
          <Metric large label="Per 1M tokens" value={dollars(((props.row.cost ?? 0) / priced()) * 1e6)} />
        </If>
        <If when={read() > 0}>
          <Metric large label="Cache hit" value={percent(props.row.tokens.cacheRead / read())} />
        </If>
      </View>
      {/* A cost nobody knows is not zero, so its line shows tokens. */}
      <UsageChart report={props.report} metric={unknown() ? "tokens" : props.metric} />
      <View class="flex-row flex-wrap gap-x-10 gap-y-8 pb-2">
        <If when={!unknown()}>
          <CostShares totals={props.report.totals} />
        </If>
        <TokenShares tokens={props.row.tokens} />
        <If when={!unknown()}>
          <SpeedShares totals={props.report.totals} />
        </If>
      </View>
    </View>
  );
}

export function ModelDialog(props: { source: UsageSource; metric: "cost" | "tokens" }) {
  const row = computed(() => {
    const wanted = openModel();
    return wanted ? props.source.report().models.find((one) => one.provider === wanted.provider && one.model === wanted.model) : undefined;
  });
  const own = computed(() => (row() ? props.source.model(row()!.provider, row()!.model) : null));
  const unpriced = computed(() => (row()?.unpricedTokens ?? 0) > 0);
  const share = () => {
    const all = props.source.report().totals.cost;
    const cost = row()?.cost;
    return cost === null || cost === undefined || all <= 0 ? "" : ` · ${percent(cost / all)} of cost`;
  };
  return (
    <Dialog
      open={row() !== undefined}
      onOpenChange={(open) => {
        if (!open) openModel.set(null);
      }}
      size="xl"
      title={row()?.model ?? ""}
      footer={
        unpriced() ? (
          <View class="min-w-0 flex-1 flex-row items-center gap-3">
            <Text class="min-w-0 flex-1 text-xs text-muted-foreground">{`${tokens(row()?.unpricedTokens ?? 0)} tokens have no known price`}</Text>
            <Button
              label="Set price"
              onPress={() =>
                batch(() => {
                  openPrices.set({ model: row()?.model ?? "" });
                  openModel.set(null);
                })
              }
            />
          </View>
        ) : undefined
      }
    >
      <If when={row()}>
        {(shown) => (
          <>
            <View class="flex-row items-center gap-2">
              <ProviderIcon provider={shown().provider} size="sm" />
              <Text class="text-sm text-muted-foreground">{`${providerLabels[shown().provider]}${share()}`}</Text>
            </View>
            <ScrollArea class="min-h-0 shrink">
              <If when={own()}>{(report) => <Details row={shown()} report={report()} metric={props.metric} />}</If>
            </ScrollArea>
          </>
        )}
      </If>
    </Dialog>
  );
}
