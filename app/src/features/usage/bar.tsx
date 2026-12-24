// What the bar above the Usage page shows: whose usage, how long, and which side of it.
import { Text, View } from "nsh";
import { shortcutFor } from "../../shell/api";
import { Button, Checkbox, Popover, ProviderIcon, providerLabels, Tabs } from "../../ui";
import type { UsageServer } from "./data";
import { allProviders, days, hidden, metric, openPrices, periods, servers, setDays, setHidden, setMetric, source, type Days, type Metric } from "./state";

const Slash = () => <Text class="text-sm text-muted-foreground">/</Text>;

const tones = { ready: "text-muted-foreground", busy: "text-info-foreground", trouble: "text-destructive-foreground" };

function Environments() {
  const all = (): readonly UsageServer[] => (metric() === "limits" ? source()?.limits().servers : source()?.report().servers) ?? [];
  const picked = (key: string) => servers()?.includes(key) ?? true;
  const some = () => all().filter((server) => picked(server.key));
  const label = () => {
    if (some().length === all().length) return "All environments";
    return some().length === 1 ? some()[0]!.name : some().length === 0 ? "No environments" : `${some().length} environments`;
  };
  const pick = (key: string, on: boolean) => {
    const next = all().map((server) => server.key).filter((one) => (one === key ? on : picked(one)));
    // All of them means those that come later too.
    servers.set(next.length === all().length ? null : next);
  };
  return (
    <Popover width="md" padding="compact" align="start" trigger={<Button size="sm" variant="ghost" trailingIcon="chevron-down" label={label()} accessibilityLabel={`Environments: ${label()}`} />}>
      <View class="gap-1">
        <If when={all().length > 1}>
          <Checkbox class="min-h-7" label="All environments" checked={some().length === all().length} indeterminate={some().length > 0 && some().length < all().length} onChange={(on) => servers.set(on ? null : [])} />
          <View class="h-px bg-border" />
        </If>
        <Each of={all()} key={(server) => server.key}>
          {(server) => (
            <View class="min-h-7 flex-row items-center gap-3">
              <Checkbox class="min-w-0 flex-1" label={server().name} checked={picked(server().key)} onChange={(on) => pick(server().key, on)} />
              <Text class={`shrink-0 text-xs ${tones[server().tone]}`}>{server().status}</Text>
            </View>
          )}
        </Each>
        <If when={all().length === 0}>
          <Text class="py-1 text-sm text-muted-foreground">No environment is connected.</Text>
        </If>
      </View>
    </Popover>
  );
}

function Providers() {
  const shown = () => allProviders.filter((provider) => !hidden().includes(provider));
  const label = () => {
    if (shown().length === allProviders.length) return "All providers";
    return shown().length === 1 ? providerLabels[shown()[0]!] : shown().length === 0 ? "No providers" : `${shown().length} providers`;
  };
  return (
    <Popover width="sm" padding="compact" align="start" trigger={<Button size="sm" variant="ghost" trailingIcon="chevron-down" label={label()} accessibilityLabel={`Providers: ${label()}`} />}>
      <View class="gap-1">
        <Each of={allProviders} key={(provider) => provider}>
          {(provider) => (
            <View class="min-h-7 flex-row items-center gap-3">
              <Checkbox
                class="min-w-0 flex-1"
                label={providerLabels[provider()]}
                checked={shown().includes(provider())}
                onChange={(on) => setHidden(on ? hidden().filter((one) => one !== provider()) : [...hidden(), provider()])}
              />
              <ProviderIcon provider={provider()} size="sm" />
            </View>
          )}
        </Each>
      </View>
    </Popover>
  );
}

export function UsageBar() {
  const limits = () => metric() === "limits";
  const busy = () => (limits() ? source()?.limits().busy : source()?.report().standing === "loading" || source()?.report().partial) ?? false;
  const refresh = () => (limits() ? "Refresh limits" : "Refresh usage");
  return (
    <View class="min-w-0 flex-1 flex-row items-center gap-2">
      <Text class="shrink-0 text-sm font-semibold text-foreground" role="header">
        Usage
      </Text>
      <Slash />
      <Environments />
      <Slash />
      <Providers />
      <View class="flex-1" />
      <If when={!limits()}>
        <Tabs
          variant="segmented"
          accessibilityLabel="Time"
          tabs={periods.map((period) => ({ value: String(period.days), label: period.label }))}
          value={String(days())}
          onChange={(next) => setDays(Number(next) as Days)}
        />
      </If>
      <Tabs
        variant="segmented"
        accessibilityLabel="What to show"
        tabs={[{ value: "cost", label: "Cost" }, { value: "tokens", label: "Tokens" }, { value: "limits", label: "Limits" }]}
        value={metric()}
        onChange={(next) => setMetric(next as Metric)}
      />
      <If when={!limits()}>
        <Button size="icon-sm" variant="ghost" icon="sliders-horizontal" accessibilityLabel="Model prices" hint="Model prices" onPress={() => openPrices.set({ model: "" })} />
      </If>
      <Button size="icon-sm" variant="ghost" icon="refresh-cw" accessibilityLabel={refresh()} hint={refresh()} keys={shortcutFor("usage.refresh")} loading={busy()} onPress={() => source()?.refresh()} />
    </View>
  );
}
