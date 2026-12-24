// Who used what: by model, by day or hour, by account.
import { signal, Text, View, type JSX } from "nsh";
import { Button as Press } from "nsh/base";
import { cx, focusRing, ProviderIcon, providerLabels, Tabs } from "../../ui";
import { providerColors } from "./chart";
import type { UsageByAccount, UsageByModel, UsageProvider, UsageReport } from "./data";
import { allTokens, unfinished } from "./parts";
import { openModel } from "./state";
import { dollars, percent, tokens } from "./words";

type By = "model" | "time" | "account";

const by = signal<By>("model");

const NUMBER = "w-24 shrink-0 pl-4 text-right tabular-nums";

function Heads(props: { first: string; numbers: readonly string[]; ranked?: boolean }) {
  return (
    <View class="flex-row items-center border-b border-border py-2" role="row">
      <If when={props.ranked}>
        <Text class="w-8 shrink-0 pl-2 text-xs text-muted-foreground">#</Text>
      </If>
      <Text class={cx("min-w-0 flex-1 text-xs text-muted-foreground", !props.ranked && "pl-2")}>{props.first}</Text>
      <Each of={props.numbers} key={(name) => name}>
        {(name, index) => <Text class={cx(NUMBER, "text-xs text-muted-foreground", index() === props.numbers.length - 1 && "pr-2")}>{name()}</Text>}
      </Each>
    </View>
  );
}

const Nothing = () => <Text class="py-6 text-center text-sm text-muted-foreground">No activity in this window.</Text>;

/** How a row compares with the biggest one. */
function Bar(props: { provider: UsageProvider; part: number }) {
  return (
    <If when={props.part > 0}>
      <View class="mt-1.5 h-0.5 w-48 max-w-full" accessibilityElementsHidden>
        <View class="h-0.5 min-w-2 rounded-full" style={{ width: `${props.part * 100}%`, backgroundColor: providerColors[props.provider] }} />
      </View>
    </If>
  );
}

function Numbers(props: { values: readonly string[]; still?: boolean; strong: number }) {
  return (
    <Each of={props.values} key={(_, index) => index}>
      {(value, index) => (
        <Text class={cx(NUMBER, "text-sm", index() === props.strong ? "text-foreground" : "text-muted-foreground", index() === props.values.length - 1 && "pr-2", unfinished(props.still === true))}>
          {value()}
        </Text>
      )}
    </Each>
  );
}

function Models(props: { report: UsageReport; metric: "cost" | "tokens" }) {
  const money = () => props.metric === "cost";
  const value = (row: UsageByModel) => (money() ? (row.cost ?? 0) : allTokens(row.tokens));
  const rows = () => (money() ? props.report.models : [...props.report.models].sort((a, b) => allTokens(b.tokens) - allTokens(a.tokens)));
  const peak = () => Math.max(0, ...rows().map(value));
  const total = () => (money() ? props.report.totals.cost : allTokens(props.report.totals.tokens));
  const share = (row: UsageByModel) => ((money() && row.cost === null) || total() <= 0 ? "" : percent(value(row) / total()));
  const cost = (row: UsageByModel) => (row.cost === null || row.cost === undefined ? "Unpriced" : dollars(row.cost));
  const still = (row: UsageByModel) => props.report.providers.some((one) => one.provider === row.provider && one.growing);
  return (
    <View role="table" accessibilityLabel="Usage by model">
      <Heads first="Model" numbers={["Cost", "Share", "Tokens"]} ranked />
      <If when={rows().length > 0} else={<Nothing />}>
        <Each of={rows()} key={(row) => row.key}>
          {(row, index) => (
            <Press
              class={cx("min-h-11 flex-row items-center border-b border-border/50 py-2 hover:bg-muted/50", focusRing)}
              accessibilityLabel={`${row().model}, ${cost(row())}, ${tokens(allTokens(row().tokens))} tokens`}
              onPress={() => openModel.set({ provider: row().provider, model: row().model })}
            >
              <Text class="w-8 shrink-0 pl-2 text-xs text-muted-foreground tabular-nums">{index() + 1}</Text>
              <View class="min-w-0 flex-1">
                <View class="flex-row items-center gap-2">
                  <ProviderIcon provider={row().provider} size="sm" />
                  <Text class="min-w-0 shrink truncate text-sm text-foreground">{row().model}</Text>
                </View>
                <Bar provider={row().provider} part={peak() > 0 ? value(row()) / peak() : 0} />
              </View>
              <Numbers values={[cost(row()), share(row()), tokens(allTokens(row().tokens))]} strong={row().cost === null ? -1 : 0} still={still(row())} />
            </Press>
          )}
        </Each>
      </If>
    </View>
  );
}

function Times(props: { report: UsageReport }) {
  const providers = () => props.report.providers;
  const sum = (values: readonly number[]) => values.reduce((all, value) => all + value, 0);
  // The newest first; what is not there yet is not a row.
  const rows = () => [...props.report.periods].reverse();
  const heads = () => [...providers().map((row) => providerLabels[row.provider]), "Total", "Tokens"];
  return (
    <View role="table" accessibilityLabel="Usage by time">
      <Heads first={props.report.hourly ? "Hour" : "Day"} numbers={heads()} />
      <If when={rows().length > 0 && providers().length > 0} else={<Nothing />}>
        <Each of={rows()} key={(row) => row.key}>
          {(row) => (
            <View class="min-h-9 flex-row items-center border-b border-border/50 hover:bg-muted/50" role="row">
              <Text class="min-w-0 flex-1 truncate pl-2 text-sm text-foreground">{row().long}</Text>
              <Numbers values={[...row().cost.map(dollars), dollars(sum(row().cost)), tokens(sum(row().tokens))]} strong={providers().length} still={props.report.partial} />
            </View>
          )}
        </Each>
      </If>
    </View>
  );
}

function Accounts(props: { report: UsageReport; metric: "cost" | "tokens" }) {
  const money = () => props.metric === "cost";
  const value = (row: UsageByAccount) => (money() ? row.cost : row.tokens);
  const rows = () => [...props.report.accounts].sort((a, b) => value(b) - value(a));
  const peak = () => Math.max(0, ...rows().map(value));
  const total = () => rows().reduce((sum, row) => sum + value(row), 0);
  const where = (row: UsageByAccount) => (row.server ? `${row.server} · ${row.folder}` : row.folder);
  return (
    <View role="table" accessibilityLabel="Usage by account">
      <Heads first="Account" numbers={["Cost", "Share", "Tokens"]} />
      <If when={rows().length > 0} else={<Nothing />}>
        <Each of={rows()} key={(row) => row.key}>
          {(row) => (
            <View class="min-h-11 flex-row items-center border-b border-border/50 py-2 hover:bg-muted/50" role="row">
              <View class="min-w-0 flex-1 pl-2">
                <View class="flex-row items-center gap-2">
                  <ProviderIcon provider={row().provider} size="sm" />
                  <Text class="shrink-0 text-sm text-foreground">{row().name}</Text>
                  <Text class="min-w-0 shrink truncate text-xs text-muted-foreground">{where(row())}</Text>
                </View>
                <Bar provider={row().provider} part={peak() > 0 ? value(row()) / peak() : 0} />
              </View>
              <Numbers values={[dollars(row().cost), total() > 0 ? percent(value(row()) / total()) : "", tokens(row().tokens)]} strong={0} still={props.report.partial} />
            </View>
          )}
        </Each>
      </If>
    </View>
  );
}

export function Breakdown(props: { report: UsageReport; metric: "cost" | "tokens" }) {
  return (
    <View class="gap-3">
      <View class="flex-row items-center justify-between gap-3">
        <Text class="text-sm font-medium text-foreground" role="header">
          Breakdown
        </Text>
        <Tabs
          variant="segmented"
          accessibilityLabel="Usage breakdown"
          tabs={[{ value: "model", label: "Model" }, { value: "time", label: props.report.hourly ? "Hour" : "Day" }, { value: "account", label: "Account" }]}
          value={by()}
          onChange={(next) => by.set(next as By)}
        />
      </View>
      <Each of={[by()]} key={(one) => one}>
        {(one): JSX.Element => {
          if (one() === "time") return <Times report={props.report} />;
          return one() === "account" ? <Accounts report={props.report} metric={props.metric} /> : <Models report={props.report} metric={props.metric} />;
        }}
      </Each>
    </View>
  );
}
