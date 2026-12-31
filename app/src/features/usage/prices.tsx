// Prices for models whose price is unknown or not the one that is paid.
import { batch, computed, signal, Text, untracked, View } from "nsh";
import { client, confirm, localKey } from "../../shell/api";
import { Button, Dialog, Input, Menu, ScrollArea, Select } from "../../ui";
import { usage, type UsagePrice } from "./data";
import { openPrices, source } from "./state";

type Field = Exclude<keyof UsagePrice, "model">;

const rates: readonly { field: Field; label: string; optional: boolean }[] = [
  { field: "input", label: "Input", optional: false },
  { field: "output", label: "Output", optional: false },
  { field: "cacheRead", label: "Cache read", optional: true },
  { field: "cacheWrite", label: "Cache write", optional: true },
];
const blank = (model: string): UsagePrice => ({ model, countsAs: "", input: "", output: "", cacheRead: "", cacheWrite: "" });
const same = (a: readonly UsagePrice[], b: readonly UsagePrice[]) => JSON.stringify(a) === JSON.stringify(b);

interface Line {
  id: number;
  price: UsagePrice;
  /** It was there before. */
  known: boolean;
  /** Goes back to the automatic price with the next save. */
  removed: boolean;
}

// The heads and the fields below them are boxes of the same shares, so they line up.
const NAME = "min-w-0 flex-[7]";
const CELL = "min-w-0 flex-[4]";

function PriceTable(props: { model: string; close: () => void }) {
  let ids = 0;
  const line = (price: UsagePrice, known: boolean): Line => ({ id: (ids += 1), price, known, removed: false });
  const servers = () => client().connections();
  const server = signal(untracked(servers)[0]?.server ?? localKey());
  const before = signal<readonly UsagePrice[]>([]);
  const lines = signal<readonly Line[]>([]);
  const failure = signal<string | null>(null);
  const saving = signal(false);
  /** The row that is being typed in: what it still lacks is no mistake yet. */
  const typing = signal<number | null>(null);

  const load = (key: string) =>
    batch(() => {
      const prices = usage.prices(key);
      server.set(key);
      before.set(prices);
      lines.set(prices.map((price) => line(price, true)));
      failure.set(null);
    });
  const add = (model: string) => {
    const next = line(blank(model), false);
    batch(() => {
      lines.update((all) => [...all, next]);
      typing.set(next.id);
    });
  };
  untracked(() => {
    load(server());
    if (props.model && !before().some((price) => price.model === props.model)) add(props.model);
  });

  const kept = computed(() => lines().filter((one) => !one.removed));
  const after = () => kept().map((one) => one.price);
  const problems = computed(() => usage.priceProblems(after()));
  const problem = (one: Line) => {
    const found = problems().find((each) => kept()[each.row]?.id === one.id);
    return found && !(found.unfinished && typing() === one.id) ? found.text : null;
  };
  const changed = () => !same(before(), after());
  const change = (one: Line, part: Partial<UsagePrice>) =>
    batch(() => {
      failure.set(null);
      lines.update((all) => all.map((each) => (each.id === one.id ? { ...each, price: { ...each.price, ...part } } : each)));
    });
  const drop = (one: Line) => lines.update((all) => (one.known ? all.map((each) => (each.id === one.id ? { ...each, removed: !each.removed } : each)) : all.filter((each) => each.id !== one.id)));
  const pickServer = async (key: string) => {
    if (changed() && !(await confirm({ title: "Discard changes?", description: "The prices you typed for this environment are not saved.", confirmLabel: "Discard changes", destructive: true }))) return;
    load(key);
  };
  const save = async () => {
    saving.set(true);
    try {
      await usage.savePrices(server(), before(), after());
      props.close();
    } catch (error) {
      failure.set(error instanceof Error ? error.message : String(error));
    } finally {
      saving.set(false);
    }
  };
  /** Models that were used and have no line yet, the ones without a price first. */
  const used = () => {
    const known = new Set(lines().map((one) => one.price.model));
    const models = source()?.report().models ?? [];
    return [...new Set([...models.filter((one) => one.unpricedTokens > 0), ...models].map((one) => one.model))].filter((model) => !known.has(model));
  };
  return (
    <>
      <View class="flex-row items-center gap-2">
        <If when={servers().length > 1}>
          <Select
            size="compact"
            class="min-w-40"
            accessibilityLabel="Environment"
            options={servers().map((connection) => ({ value: connection.server, label: connection.label }))}
            value={server()}
            onChange={(key) => void pickServer(key)}
          />
        </If>
        <Text class="min-w-0 flex-1 text-xs text-muted-foreground">US dollars per million tokens</Text>
        <Menu
          align="end"
          trigger={<Button size="sm" variant="outline" icon="plus" label="Add model" disabled={saving()} />}
          items={[...used().slice(0, 12).map((model) => ({ label: model, onSelect: () => add(model) })), used().length > 0 && "separator", { label: "Another model", icon: "plus" as const, onSelect: () => add("") }]}
        />
      </View>
      <If when={lines().length > 0} else={<Text class="py-8 text-center text-sm text-muted-foreground">Every model has its automatic price.</Text>}>
        <View class="flex-row gap-2 border-b border-border pb-2 pr-8">
          <View class={NAME}>
            <Text class="text-xs text-muted-foreground">Model</Text>
          </View>
          <View class={NAME}>
            <Text class="text-xs text-muted-foreground">Map to</Text>
          </View>
          <Each of={rates} key={(rate) => rate.field}>
            {(rate) => (
              <View class={CELL}>
                <Text class="truncate text-xs text-muted-foreground">{rate().label}</Text>
              </View>
            )}
          </Each>
        </View>
        <ScrollArea class="min-h-0 shrink" contentClass="gap-2 pb-1">
          <Each of={lines()} key={(one) => one.id}>
            {(one) => {
              const name = () => one().price.model || "new model";
              return (
                <View class="gap-1" onFocusIn={() => typing.set(one().id)} onFocusOut={() => typing() === one().id && typing.set(null)}>
                  <View class="min-h-7 flex-row items-center gap-2">
                    <View class={NAME}>
                      <If
                        when={!one().known}
                        else={<Text class={`text-sm ${one().removed ? "text-muted-foreground line-through" : "text-foreground"}`}>{one().price.model}</Text>}
                      >
                        <Input size="compact" accessibilityLabel="New model ID" placeholder="Model ID" value={one().price.model} autoFocus={untracked(() => !one().price.model)} disabled={saving()} onChange={(model) => change(one(), { model })} />
                      </If>
                    </View>
                    <If when={!one().removed} else={<Text class="min-w-0 flex-[23] text-sm text-muted-foreground">Automatic pricing after saving</Text>}>
                      <View class={NAME}>
                        <Input size="compact" accessibilityLabel={`Map ${name()} to model`} placeholder="Optional" value={one().price.countsAs} disabled={saving()} onChange={(countsAs) => change(one(), { countsAs })} />
                      </View>
                      <If when={!one().price.countsAs.trim()} else={<Text class="min-w-0 flex-[16] truncate text-sm text-muted-foreground">{`Counted as ${one().price.countsAs.trim()}`}</Text>}>
                        <Each of={rates} key={(rate) => rate.field}>
                          {(rate) => (
                            <View class={CELL}>
                              <Input
                                size="compact"
                                accessibilityLabel={`${rate().label} price for ${name()}`}
                                placeholder={rate().optional ? "Input" : "0.00"}
                                value={one().price[rate().field]}
                                disabled={saving()}
                                onChange={(text) => change(one(), { [rate().field]: text })}
                              />
                            </View>
                          )}
                        </Each>
                      </If>
                    </If>
                    <Button
                      size="icon-xs"
                      variant="ghost"
                      icon={one().known && !one().removed ? "rotate-ccw" : one().removed ? "undo-2" : "x"}
                      hint={one().removed ? "Undo reset" : one().known ? "Reset to automatic" : "Remove row"}
                      accessibilityLabel={one().removed ? `Undo reset for ${name()}` : one().known ? `Reset price for ${name()} to automatic` : "Remove new model"}
                      disabled={saving()}
                      onPress={() => drop(one())}
                    />
                  </View>
                  <If when={problem(one())}>
                    {(text) => (
                      <Text class="text-xs text-destructive-foreground" role="alert">
                        {text()}
                      </Text>
                    )}
                  </If>
                </View>
              );
            }}
          </Each>
        </ScrollArea>
      </If>
      <Text class="text-xs text-muted-foreground">Blank cache rates use the input price. Enter 0 for free tokens. A mapped model’s usage counts as the model it maps to.</Text>
      <If when={failure()}>
        {(text) => (
          <Text class="text-sm text-destructive-foreground" role="alert">
            {`Not saved · ${text()}`}
          </Text>
        )}
      </If>
      <View class="flex-row justify-end gap-2 pb-2 pt-2">
        <Button variant="outline" label="Cancel" disabled={saving()} onPress={props.close} />
        <Button label="Save changes" loading={saving()} disabled={!changed() || problems().length > 0} onPress={() => void save()} />
      </View>
    </>
  );
}

export function PriceDialog() {
  const close = () => openPrices.set(null);
  return (
    <Dialog open={openPrices() !== null} onOpenChange={(open) => !open && close()} size="xl" title="Custom model prices">
      <If when={openPrices()}>{(asked) => <PriceTable model={untracked(asked).model} close={close} />}</If>
    </Dialog>
  );
}
