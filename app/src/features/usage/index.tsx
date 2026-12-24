// Usage: tokens and costs over time, and the limits of each account.
import { cleanup, effect, Text, untracked, View, type JSX } from "nsh";
import { registerCommands } from "../../shell/api";
import { Button, EmptyState, ScrollArea, Skeleton, Tabs } from "../../ui";
import { AccessQuestion } from "./access";
import { usage, type UsageStanding } from "./data";
import { Limits } from "./limits";
import { ModelDialog } from "./model";
import { Overview } from "./overview";
import { PriceDialog } from "./prices";
import { days, filter, metric, openModel, openPrices, periods, setDays, setMetric, source, type Days, type Metric } from "./state";

export { MetricTabs, UsageBar } from "./bar";

function Loading() {
  return (
    <View class="gap-8" accessibilityLabel="Loading usage" role="status">
      <View class="flex-row gap-6">
        <View class="w-64 gap-5">
          <Skeleton class="h-10 w-40" />
          <Skeleton class="h-9 w-full" />
          <Skeleton class="h-9 w-full" />
        </View>
        <Skeleton shape="card" class="h-56 flex-1" />
      </View>
      <Skeleton class="h-12 w-full" />
      <Skeleton class="h-40 w-full" />
    </View>
  );
}

/** Which stretch of time, above what it changes. */
function Range(props: { shown: string }) {
  return (
    <View class="mb-6 flex-row flex-wrap items-center gap-2">
      <Tabs
        variant="segmented"
        accessibilityLabel="Time"
        tabs={periods.map((period) => ({ value: String(period.days), label: period.label }))}
        value={String(days())}
        onChange={(next) => setDays(Number(next) as Days)}
      />
      <Text class="min-w-0 flex-1 truncate pl-1 text-xs text-muted-foreground">{props.shown}</Text>
      <Button size="compact" variant="ghost-muted" icon="sliders-horizontal" label="Model prices" onPress={() => openPrices.set({ model: "" })} />
    </View>
  );
}

function Notes(props: { notes: readonly string[] }) {
  return (
    <If when={props.notes.length > 0}>
      <View class="mt-8 gap-1 border-t border-border pt-3">
        <Each of={props.notes} key={(note) => note}>
          {(note) => <Text class="text-xs text-muted-foreground">{note()}</Text>}
        </Each>
      </View>
    </If>
  );
}

export function UsagePage() {
  const own = usage.open(untracked(filter));
  effect(() => own.show(filter()));
  source.set(own);
  cleanup(() => {
    source.set(null);
    openModel.set(null);
    openPrices.set(null);
  });
  const show = (id: string, title: string, next: Metric) => ({ id, title, run: () => setMetric(next) });
  registerCommands([
    show("usage.cost", "Usage: cost", "cost"),
    show("usage.tokens", "Usage: tokens", "tokens"),
    show("usage.limits", "Usage: limits", "limits"),
    ...periods.map((period) => ({ id: period.command, title: period.title, enabled: () => metric() !== "limits", run: () => setDays(period.days) })),
    { id: "usage.refresh", title: "Refresh usage", icon: "refresh-cw" as const, run: () => own.refresh() },
    { id: "usage.prices", title: "Model prices", icon: "sliders-horizontal" as const, run: () => openPrices.set({ model: "" }) },
  ]);

  const limits = () => metric() === "limits";
  /** Cost or tokens, also in the moment the page changes to the limits. */
  const side = () => (metric() === "tokens" ? "tokens" : "cost");
  const standing = (): UsageStanding | "access" | "nothing" => {
    if (own.report().access.length > 0) return "access";
    const now = limits() ? own.limits().standing : own.report().standing;
    return now === "shown" && limits() && own.limits().accounts.length === 0 ? "nothing" : now;
  };
  const ranged = () => !limits() && ["shown", "loading", "failed"].includes(standing());
  const what = () => (limits() ? "limits" : "usage");
  const page = (state: UsageStanding | "access" | "nothing"): JSX.Element => {
    switch (state) {
      case "access":
        return <AccessQuestion requests={own.report().access} />;
      case "none":
        return <EmptyState class="min-h-96" icon="chart-no-axes-column" title={`Connect an environment to see ${what()}.`} />;
      case "unpicked":
        return <EmptyState class="min-h-96" icon="chart-no-axes-column" title={`Select an environment to see ${what()}.`} />;
      case "nothing":
        return <EmptyState class="min-h-96" icon="gauge" title="No limits to show" description="No provider on the selected environments reports subscription limits." />;
      case "loading":
        return <Loading />;
      case "failed":
        return (
          <EmptyState
            class="min-h-96"
            icon="chart-no-axes-column"
            title={`This environment could not report ${what()}.`}
            description={(limits() ? own.limits().notes : own.report().notes)[0]}
            actions={<Button size="sm" variant="outline" label="Try again" onPress={() => own.refresh()} />}
          />
        );
      case "shown":
        return (
          <View>
            <If when={!limits()} else={<Limits limits={own.limits()} />}>
              <Overview report={own.report()} metric={side()} />
            </If>
            <Notes notes={limits() ? own.limits().notes : own.report().notes} />
          </View>
        );
    }
  };
  return (
    <View class="min-h-0 flex-1">
      <ScrollArea contentClass="px-6 pb-12 pt-6">
        <View class="mx-auto w-full max-w-240">
          <If when={ranged()}>
            <Range shown={own.report().window} />
          </If>
          <Each of={[standing()]} key={(state) => state}>
            {(state) => page(untracked(state))}
          </Each>
        </View>
      </ScrollArea>
      <ModelDialog source={own} metric={side()} />
      <PriceDialog />
    </View>
  );
}
