// Choosing a model and what it lets one choose, for the rows that name one.
import { signal, effect, Text, View } from "nsh";
import type { ModelChoice } from "vanish-native";
import { client } from "../../shell/api";
import { Button, Combobox, Popover, Select, type Option } from "../../ui";
import type { Bound } from "./bound";
import type { Entry } from "./catalogue/types";
import { bind } from "./bound";
import { SettingRow } from "./row";
import { scope } from "./scope";
import { settingsData } from "./source";

interface Selection {
  instanceId: string;
  model: string;
  options?: { id: string; value: string | boolean }[];
}

/** The models of the server in view; of several servers the first connected one. */
function useModels() {
  const models = signal<readonly ModelChoice[]>([]);
  effect(() => {
    const server = scope().server ?? client().connections().find((connection) => connection.connected)?.server;
    if (server === undefined) models.set([]);
    else {
      models.set(settingsData().ModelChoices.now(server));
      settingsData().ModelChoices.onChange(server, models.set);
    }
  });
  return models;
}

const NONE = "none";
const keyOf = (model: { instanceId: string; model: string }) => `${model.instanceId}/${model.model}`;

/** The choices of a model, such as its effort, behind a button that names them. */
function Traits(props: { model: ModelChoice; selection: Selection; label: string; disabled: boolean; onChange: (selection: Selection) => void }) {
  const chosen = (id: string) => {
    const given = props.selection.options?.find((option) => option.id === id)?.value;
    return given === undefined ? props.model.options.find((option) => option.id === id)?.defaultValue ?? null : String(given);
  };
  const summary = () =>
    props.model.options
      .map((option) => (option.toggle ? (chosen(option.id) === "true" ? option.label : null) : option.choices.find((choice) => choice.id === chosen(option.id))?.label))
      .filter(Boolean)
      .join(" · ") || "Options";
  const change = (id: string, value: string, toggle: boolean) =>
    props.onChange({
      ...props.selection,
      options: [...(props.selection.options ?? []).filter((option) => option.id !== id), { id, value: toggle ? value === "true" : value }],
    });
  return (
    <Popover
      width="sm"
      padding="compact"
      align="end"
      trigger={<Button variant="outline" size="sm" label={summary()} disabled={props.disabled} accessibilityLabel={`${props.label} options: ${summary()}`} />}
    >
      <View class="gap-2 py-1">
        <Each of={props.model.options} key={(option) => option.id}>
          {(option) => (
            <View class="flex-row items-center gap-2">
              <Text class="min-w-0 flex-1 text-sm text-foreground truncate">{option().label}</Text>
              <Select
                class="w-32 min-w-32"
                size="compact"
                accessibilityLabel={option().label}
                options={
                  option().toggle
                    ? [
                        { value: "false", label: "Off" },
                        { value: "true", label: "On" },
                      ]
                    : option().choices.map((choice) => ({ value: choice.id, label: choice.label }))
                }
                value={chosen(option().id)}
                onChange={(value) => change(option().id, value, option().toggle)}
              />
            </View>
          )}
        </Each>
      </View>
    </Popover>
  );
}

/** `none` names the choice of no model, where there is one. */
export function ModelRow(props: { entry: Entry; none?: string; bound?: Bound }) {
  const { entry } = props;
  const bound = props.bound ?? bind(entry);
  const models = useModels();
  const mixed = () => bound.server()?.mixed === true;
  const selection = () => (mixed() ? null : (bound.value() as Selection | null));
  const chosen = () => {
    const at = selection();
    return at ? models().find((model) => keyOf(model) === keyOf(at)) : undefined;
  };
  const options = (): Option[] => {
    const list: Option[] = models().map((model) => ({
      value: keyOf(model),
      label: model.name,
      description: model.problem ?? undefined,
      group: model.account,
      disabled: model.problem !== null && model.problem !== undefined,
    }));
    const at = selection();
    // Signed out, removed or not known yet: it stays the choice until another is made.
    if (at && !chosen()) list.unshift({ value: keyOf(at), label: at.model, description: "Not offered by any account now" });
    if (props.none) list.unshift({ value: NONE, label: props.none });
    return list;
  };
  return (
    <SettingRow
      entry={entry}
      bound={bound}
      note={
        !bound.locked() && models().length === 0 ? <Text class="text-xs text-muted-foreground">Sign in to an account under Providers to choose a model.</Text> : null
      }
    >
      <View class="flex-row flex-wrap items-center gap-2">
        <Combobox
          class="w-56"
          accessibilityLabel={entry.title}
          placeholder={mixed() ? "Mixed" : undefined}
          disabled={bound.locked()}
          empty="No model has this name"
          options={options()}
          value={mixed() ? null : selection() ? keyOf(selection()!) : NONE}
          onChange={(value) => {
            if (value === null) return;
            if (value === NONE) return bound.set(null);
            const model = models().find((item) => keyOf(item) === value);
            if (model) bound.set({ instanceId: model.instanceId, model: model.model });
          }}
        />
        {selection() && chosen() && chosen()!.options.length > 0 ? (
          <Traits model={chosen()!} selection={selection()!} label={entry.title} disabled={bound.locked()} onChange={bound.set} />
        ) : null}
      </View>
    </SettingRow>
  );
}
