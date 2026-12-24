// Which account, model and effort the next message goes to.
import { batch, cleanup, computed, effect, keymap, Scroll, signal, Text, untracked, View, windowSize, type InputRef, type JSX, type ListRef, List } from "nsh";
import { Button as Press } from "nsh/base";
import { Badge, Button, cx, focusRing, Icon, monogram, onPhone, phone, Popover, ProviderIcon, ScrollArea, SearchInput, Select, Switch, tooltip } from "../../ui";
import { attempt, provideKeyContext, registerCommands, setting, shortcutFor } from "../../shell/api";
import type { Composing, Model, ModelOption, ModelSelection, ProviderInstance } from "./data";
import { onModel, optionValue, reasoningOption, withOption } from "./logic";
import { effortBars, instanceOf, modelOf, optionsText } from "./modes";
import { hasKeys } from "./state";

const FAVORITES = "favorites";
const ROW = onPhone() ? 48 : 32;

interface Row {
  id: string;
  instance: ProviderInstance;
  model: Model;
}

/** The vendor's mark, or for the replay agent, which has none, the letters of its name. */
function ProviderMark(props: { instance: ProviderInstance; size: "md" | "lg" }) {
  return (
    <If when={props.instance.driver} else={<Text class="shrink-0 text-2xs font-semibold text-muted-foreground">{monogram(props.instance.label)}</Text>}>
      {(driver) => <ProviderIcon provider={driver()} size={props.size} />}
    </If>
  );
}

function EffortBars(props: { count: number; filled: number }) {
  return (
    <View class="h-3 shrink-0 flex-row items-end gap-0.5" accessible={false}>
      <Each of={Array.from({ length: props.count }, (_, index) => index)}>
        {(index) => <View class={cx("w-0.5 bg-muted-foreground", index() >= props.filled && "opacity-40")} style={{ height: 12 - (props.count - 1 - index()) * Math.max(1, Math.round(6 / Math.max(1, props.count - 1))) }} />}
      </Each>
    </View>
  );
}

const idOf = (instance: ProviderInstance, model: Model) => `${instance.instanceId}/${model.slug}`;

/** Lower is better; null does not match. */
function score(words: readonly string[], row: Row): number | null {
  const fields = [row.model.name, row.model.subProvider ?? "", row.instance.label, row.model.slug].map((field) => field.toLowerCase());
  let sum = 0;
  for (const word of words) {
    const slot = fields.findIndex((field) => field.includes(word));
    if (slot < 0) return null;
    const at = fields[slot]!.indexOf(word);
    sum += slot * 10 + (at === 0 ? 0 : /[^a-z0-9]/.test(fields[slot]![at - 1]!) ? 4 : 6);
  }
  return sum;
}

function OptionRow(props: { option: ModelOption; value: string | null; onChange: (value: string) => void }) {
  return (
    <View class={cx("min-h-8 flex-row items-center gap-2 px-2", phone("min-h-12 px-4"))}>
      <Text class="min-w-0 flex-1 text-sm text-popover-foreground">{props.option.label}</Text>
      <If
        when={props.option.type === "boolean"}
        else={
          <Select
            accessibilityLabel={props.option.label}
            size="xs"
            variant="ghost"
            class="min-w-0"
            value={props.value}
            options={props.option.choices.map((choice) => ({ value: choice.id, label: choice.label, description: choice.description ?? undefined }))}
            onChange={props.onChange}
          />
        }
      >
        <Switch accessibilityLabel={props.option.label} checked={props.value === "true"} onChange={(on) => props.onChange(String(on))} />
      </If>
    </View>
  );
}

/** The accounts: a column beside the models, on a phone a row above them. */
function Rail(props: { children: JSX.Element }) {
  return (
    <If when={onPhone()} else={<View class="w-11 items-center gap-1 border-r border-border py-2">{props.children}</View>}>
      <Scroll horizontal keyboardShouldPersistTaps="handled" scrollbar={false} class="shrink-0 border-b border-border" contentClass="flex-row items-center gap-1 px-3 pb-2">
        {props.children}
      </Scroll>
    </If>
  );
}

/** What the model can be told: beside the models, on a phone under them. */
function Options(props: { children: JSX.Element }) {
  return (
    <If when={onPhone()} else={<View class="w-56 border-l border-border bg-muted"><ScrollArea contentClass="p-1">{props.children}</ScrollArea></View>}>
      <View class="shrink-0 border-t border-border py-1">{props.children}</View>
    </If>
  );
}

export function ModelPicker(props: {
  data: Composing;
  /** Whose model it is, when it is not that of the chat's next messages. */
  message?: Pick<Composing, "selection" | "setSelection"> | null;
  /** The models that all get the first message, when it can go to several. */
  several?: { models: () => readonly ModelSelection[]; set: (models: readonly ModelSelection[]) => void } | null;
  /** With its options, not only its name. */
  words: boolean;
  /** How wide its button can be. */
  room: number;
  disabled: boolean;
  onClosed: () => void;
}) {
  const open = signal(false);
  const tab = signal(FAVORITES);
  const query = signal("");
  const at = signal(0);
  const legacy = signal(false);
  let search: InputRef | undefined;
  let list: ListRef | undefined;

  const providers = () => props.data.providers();
  const chosen = () => props.message ?? props.data;
  const selection = () => chosen().selection();
  const instance = computed(() => instanceOf(providers(), selection()));
  const model = computed(() => modelOf(providers(), selection()));
  const locked = () => props.data.started();
  /** Why an account cannot be chosen now. */
  const blocked = (candidate: ProviderInstance) =>
    candidate.problem ?? (locked() && !props.data.canSwitchTo(candidate.instanceId) ? "Start a new chat to use this account." : null);

  const all = computed(() => providers().flatMap((candidate) => candidate.models.map((item): Row => ({ id: idOf(candidate, item), instance: candidate, model: item }))));
  const isFavorite = (row: Row) => props.data.favorites().includes(row.id);
  const rowOf = (item: ModelSelection) => `${item.instanceId}/${item.model}`;
  const current = () => (selection() ? rowOf(selection()!) : null);
  const listed = computed(() => {
    const words = query().toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length > 0) {
      return all()
        .flatMap((row) => {
          const found = score(words, row);
          return found === null ? [] : [{ row, rank: found - (isFavorite(row) ? 24 : 0) }];
        })
        .sort((a, b) => a.rank - b.rank)
        .map(({ row }) => row);
    }
    if (tab() === FAVORITES) return all().filter(isFavorite);
    const own = all().filter((row) => row.instance.instanceId === tab());
    return [...own.filter(isFavorite), ...own.filter((row) => !isFavorite(row))];
  });
  const old = (row: Row) => row.model.isLegacy && !isFavorite(row) && row.id !== current();
  const folded = () => query() === "" && tab() !== FAVORITES && listed().some(old);
  const rows = computed(() => (folded() && !legacy() ? listed().filter((row) => !old(row)) : listed()));

  const show = () => {
    batch(() => {
      const favorites = all().some((row) => isFavorite(row) && !blocked(row.instance));
      tab.set(!locked() && favorites ? FAVORITES : (instance()?.instanceId ?? FAVORITES));
      query.set("");
      legacy.set(false);
      at.set(Math.max(0, untracked(rows).findIndex((row) => row.id === current())));
      open.set(true);
    });
  };
  const close = () => {
    if (!untracked(open)) return;
    open.set(false);
    props.onClosed();
  };
  const several = () => props.several?.models() ?? [];
  const isChosen = (row: Row) => (several().length > 0 ? several().some((item) => rowOf(item) === row.id) : row.id === current());
  /** Adds a model to the ones chosen, or takes it out. */
  const toggle = (row: Row | undefined) => {
    if (!row || blocked(row.instance)) return;
    if (!props.several) return pick(row);
    const own = untracked(selection);
    const before = untracked(several).length > 0 ? untracked(several) : own ? [own] : [];
    const without = before.filter((item) => rowOf(item) !== row.id);
    const next = without.length < before.length ? without : [...before, onModel(own, row.instance.instanceId, row.model)];
    props.several.set(next.length > 1 ? next : []);
    if (next.length === 1 && rowOf(next[0]!) !== untracked(current)) void attempt("Could not change the model", chosen().setSelection(next[0]!));
  };
  const pick = (row: Row | undefined) => {
    if (!row || blocked(row.instance)) return;
    if (untracked(several).length > 0) props.several?.set([]);
    if (row.id !== untracked(current)) void attempt("Could not change the model", chosen().setSelection(onModel(untracked(selection), row.instance.instanceId, row.model)));
  };
  const setOption = (option: ModelOption, value: string) => {
    const now = untracked(selection);
    if (now) void attempt("Could not change the model", chosen().setSelection(withOption(now, option.id, value)));
  };
  const stepEffort = (step: 1 | -1) => {
    const option = reasoningOption(untracked(model));
    const now = untracked(selection);
    if (!option || !now || option.choices.length < 2) return;
    const index = option.choices.findIndex((choice) => choice.id === optionValue(option, now));
    setOption(option, option.choices[(index + step + option.choices.length) % option.choices.length]!.id);
  };
  const move = (step: 1 | -1) => {
    const count = untracked(rows).length;
    if (count === 0) return;
    at.update((index) => (index + step + count) % count);
    list?.scrollToIndex({ index: untracked(at), animated: false, viewPosition: 0.5 });
  };
  const tabs = () => [FAVORITES, ...providers().filter((candidate) => !blocked(candidate)).map((candidate) => candidate.instanceId)];
  const stepTab = (step: 1 | -1) => {
    const ids = untracked(tabs);
    batch(() => {
      tab.set(ids[(ids.indexOf(untracked(tab)) + step + ids.length) % ids.length]!);
      query.set("");
      at.set(0);
    });
  };

  const mine = hasKeys(props.data);
  provideKeyContext("modelPickerOpen", open, mine);
  registerCommands([
    { id: "modelPicker.toggle", title: "Choose a model", icon: "sparkles", enabled: () => !props.disabled, run: () => (untracked(open) ? close() : show()) },
    { id: "composer.effort", title: "Choose the reasoning effort", icon: "gauge", enabled: () => !props.disabled && several().length === 0 && !!reasoningOption(model()), run: show },
    { id: "composer.increaseEffort", enabled: () => !props.disabled && several().length === 0 && !!reasoningOption(model()), run: () => stepEffort(1) },
    { id: "composer.decreaseEffort", enabled: () => !props.disabled && several().length === 0 && !!reasoningOption(model()), run: () => stepEffort(-1) },
    { id: "modelPicker.previousProvider", enabled: open, run: () => stepTab(-1) },
    { id: "modelPicker.nextProvider", enabled: open, run: () => stepTab(1) },
    ...Array.from({ length: 9 }, (_, index) => ({ id: `modelPicker.jump.${index + 1}`, enabled: open, run: () => pick(untracked(rows)[index]) })),
  ], mine);
  effect(() => {
    if (!open()) return;
    cleanup(keymap.bind({ up: () => move(-1), down: () => move(1) }, { when: "always", overFocused: true, repeat: true }));
    cleanup(keymap.bind("shift+enter", () => toggle(untracked(rows)[untracked(at)]), { when: "always", overFocused: true }));
  });

  const name = () => (several().length > 0 ? `${several().length} models` : (model()?.name ?? selection()?.model ?? "Choose model"));
  const options = (all = true) => (several().length > 0 ? "" : optionsText(providers(), selection(), all));
  // The field of a new chat is in the middle of the window: there is room for half of it on either side.
  const height = () => Math.min(344, Math.max(200, windowSize().height / 2 - 24));
  // A popover's trigger does not shrink by itself: beside the mark and the edges, about 7 px for a letter of the options.
  const nameRoom = () => props.room - 42 - (props.words ? 6 + (bars() ? 24 : 0) + options(!bars()).length * 7 : 0);
  const reasoning = () => reasoningOption(model());
  const bars = computed(() => (setting("effortDisplay") === "bars" ? effortBars(providers(), selection()) : null));
  const others = () => model()?.options.filter((option) => option !== reasoning()) ?? [];

  return (
    <Popover
      open={open()}
      onOpenChange={(on) => (on ? show() : close())}
      placement="top"
      align="end"
      padding="none"
      flush
      title="Choose a model"
      trigger={
        <Button
          variant="ghost-muted"
          size="sm"
          disabled={props.disabled}
          expanded={open()}
          accessibilityLabel={[name(), options()].filter(Boolean).join(", ")}
          hint="Choose a model"
          keys={shortcutFor("modelPicker.toggle")}
          testID="model"
        >
          <If when={several().length === 0 ? instance() : null}>{(account) => <ProviderMark instance={account()} size="md" />}</If>
          <If when={nameRoom() >= 32}><Text class="min-w-0 truncate text-sm font-medium text-foreground/80" style={{ maxWidth: Math.min(nameRoom(), 400) }}>{name()}</Text></If>
          <If when={several().length === 0 && props.words ? bars() : null}>{(effort) => <EffortBars count={effort().count} filled={effort().filled} />}</If>
          <If when={props.words ? options(!bars()) : ""}>{(text) => <Text class="shrink-0 text-sm text-muted-foreground">{text()}</Text>}</If>
        </Button>
      }
    >
      <View class={onPhone() ? "h-140 min-h-0 shrink" : "flex-row"} style={onPhone() ? undefined : { height: height() }} accessibilityLabel="Choose model" role="group">
        <Rail>
          <Button
            variant="ghost-muted"
            size="icon"
            icon="star"
            accessibilityLabel="Favorites"
            hint="Favorites"
            selected={tab() === FAVORITES && query() === ""}
            onPress={() => batch(() => (tab.set(FAVORITES), query.set(""), at.set(0)))}
          />
          <View class={onPhone() ? "h-6 w-px bg-border" : "h-px w-6 bg-border"} />
          <Each of={providers()} key={(candidate) => candidate.instanceId}>
            {(candidate) => (
              <View tooltip={tooltip(blocked(candidate()) ? `${candidate().label}: ${blocked(candidate())}` : candidate().label, undefined, "left")}>
                <Button
                  variant="ghost-muted"
                  size="icon"
                  accessibilityLabel={candidate().label}
                  selected={tab() === candidate().instanceId && query() === ""}
                  disabled={blocked(candidate()) !== null}
                  onPress={() => batch(() => (tab.set(candidate().instanceId), query.set(""), at.set(0)))}
                >
                  <ProviderMark instance={candidate()} size="lg" />
                </Button>
              </View>
            )}
          </Each>
        </Rail>
        <View class={onPhone() ? "min-h-0 flex-1" : "w-72"}>
          <View class="border-b border-border p-1.5">
            <SearchInput
              bare
              autoFocus={!onPhone()}
              size="sm"
              ref={(made) => (search = made)}
              accessibilityLabel="Search models"
              placeholder="Search models…"
              value={query()}
              onChange={(value) => batch(() => (query.set(value), at.set(0)))}
              onSubmit={() => {
                pick(untracked(rows)[untracked(at)]);
                close();
              }}
            />
          </View>
          <If
            when={rows().length > 0}
            else={
              <View class="flex-1 items-center justify-center p-4">
                <Text class="text-center text-sm text-muted-foreground">{query() ? "No models found" : tab() === FAVORITES ? "No favorites yet" : "No models here"}</Text>
              </View>
            }
          >
            <List
              keyboardShouldPersistTaps="handled"
              ref={(made: ListRef) => (list = made)}
              each={rows()}
              keyExtractor={(row) => row.id}
              estimatedItemSize={ROW}
              class="min-h-0 flex-1"
              contentClass={onPhone() ? "px-2 py-1" : "p-1"}
              accessibilityLabel="Models"
            >
              {(row, index) => (
                // A view: a button does not tell the modifiers of a press.
                <View
                  role="button"
                  class={cx("h-8 flex-row items-center gap-2 rounded-md px-2", phone("h-12 gap-3 active:bg-accent"), index() === at() && !onPhone() && "bg-accent", blocked(row().instance) !== null && "opacity-50", focusRing)}
                  focusable={false}
                  accessibilityState={{ selected: isChosen(row()), disabled: blocked(row().instance) !== null }}
                  tooltip={blocked(row().instance) ? tooltip(blocked(row().instance)!) : undefined}
                  accessibilityLabel={row().model.name}
                  onMouseMove={() => at.set(index())}
                  onPress={(event) => {
                    if (event.modifiers.shift) toggle(row());
                    else pick(row());
                    if (onPhone()) close();
                    else search?.focus();
                  }}
                >
                  <ProviderMark instance={row().instance} size="md" />
                  <Text class={cx("min-w-0 shrink truncate text-popover-foreground", onPhone() ? "text-base" : "text-sm")}>{row().model.name}</Text>
                  <If when={isChosen(row())}><Icon name="check" size="sm" tone="foreground" /></If>
                  <If when={row().model.subProvider}><Text class="shrink truncate text-xs text-muted-foreground">{row().model.subProvider}</Text></If>
                  <If when={row().model.isNew}><Badge label="New" variant="info" size="sm" class="self-center" /></If>
                  <View class="flex-1" />
                  <If when={onPhone() || isFavorite(row()) || index() === at()}>
                    <Button
                      variant="ghost-muted"
                      size="icon-micro"
                      accessibilityLabel={isFavorite(row()) ? "Remove from favorites" : "Add to favorites"}
                      hint={isFavorite(row()) ? "Remove from favorites" : "Add to favorites"}
                      onPress={() => void attempt("Could not change the favorites", props.data.setFavorite(row().id, !untracked(() => isFavorite(row()))))}
                    >
                      <Icon name="star" size="sm" tone={isFavorite(row()) ? "warning" : "muted"} />
                    </Button>
                  </If>
                </View>
              )}
            </List>
          </If>
          <If when={props.several && !onPhone()}>
            <Text class="border-t border-border px-3 py-1.5 text-xs text-muted-foreground">Shift-click sends to another model too</Text>
          </If>
          <If when={folded()}>
            <View class="border-t border-border p-1">
              <Button variant="ghost-muted" size="xs" icon={legacy() ? "chevron-up" : "chevron-down"} label={legacy() ? "Show less" : "Show older models"} onPress={() => legacy.update((on) => !on)} />
            </View>
          </If>
        </View>
        <Options>
          <If
            when={several().length === 0}
            else={
              <View class="gap-1 px-2 py-1.5">
                <Text class="text-xs font-medium text-muted-foreground">{`${several().length} models`}</Text>
                <Text class="text-xs text-muted-foreground">Each starts a chat in a worktree of its own.</Text>
              </View>
            }
          >
            <If when={onPhone() ? reasoning() : undefined}>
              {(levels) => <OptionRow option={levels()} value={selection() ? optionValue(levels(), selection()!) : null} onChange={(value) => setOption(levels(), value)} />}
            </If>
            <If
              when={onPhone() ? undefined : reasoning()}
              else={onPhone() ? undefined : <Text class="px-2 py-1.5 text-xs text-muted-foreground">{others().length > 0 ? "Options" : "This model has no options."}</Text>}
            >
              {(levels) => (
                <View role="radiogroup" accessibilityLabel={levels().label}>
                  <Text class="px-2 py-1.5 text-xs font-medium text-muted-foreground">{levels().label}</Text>
                  <Each of={levels().choices} key={(choice) => choice.id}>
                    {(choice) => {
                      const on = () => !!selection() && optionValue(levels(), selection()!) === choice().id;
                      return (
                        <Press
                          class={cx("h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("h-12"), focusRing)}
                          role="radio"
                          selected={on()}
                          accessibilityState={{ checked: on() }}
                          accessibilityLabel={choice().label}
                          tooltip={choice().description ? tooltip(choice().description!, undefined, "right") : undefined}
                          onPress={() => setOption(levels(), choice().id)}
                        >
                          <Text class="text-sm text-popover-foreground">{choice().label}</Text>
                          <If when={choice().id === levels().defaultValue}><Text class="text-xs text-muted-foreground">Default</Text></If>
                          <View class="flex-1" />
                          <If when={on()}><Icon name="check" size="sm" tone="foreground" /></If>
                        </Press>
                      );
                    }}
                  </Each>
                </View>
              )}
            </If>
            <If when={!onPhone() && reasoning() && others().length > 0}><View class="mx-2 my-1 h-px bg-border" /></If>
            <Each of={others()} key={(option) => option.id}>
              {(option) => <OptionRow option={option()} value={selection() ? optionValue(option(), selection()!) : null} onChange={(value) => setOption(option(), value)} />}
            </Each>
          </If>
        </Options>
      </View>
    </Popover>
  );
}
