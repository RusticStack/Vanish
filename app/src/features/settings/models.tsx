// Choosing a model and what it lets one choose, for the rows that name one.
import { effect, linkedSignal, Text, View } from "nsh";
import type { ModelChoice } from "vanish-native";
import { client } from "../../shell/api";
import { Button, Combobox, Popover, Select, type Option } from "../../ui";
import type { Bound } from "./bound";
import type { Entry } from "./catalogue/types";
import { bind } from "./bound";
import { SettingRow } from "./row";
import { scope } from "./scope";
import { settingsData } from "./source";

export interface Selection {
  instanceId: string;
  model: string;
  options?: { id: string; value: string | boolean }[];
}

/** The models a server offers. */
function useModels(server: () => string | undefined) {
  const models = linkedSignal<readonly ModelChoice[]>(() => {
    const at = server();
    return at === undefined ? [] : settingsData().ModelChoices.now(at);
  });
  effect(() => {
    const at = server();
    if (at !== undefined) settingsData().ModelChoices.onChange(at, models.set);
  });
  return models;
}

/** The server in view; of several the first connected one. */
const serverInView = () => scope().server ?? client().connections().find((connection) => connection.connected)?.server;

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

/** Chooses a model and its options. `none` names the choice of no model, where there is one. */
export function ModelPicker(props: {
  server: string | undefined;
  selection: Selection | null;
  label: string;
  none?: string;
  /** Shown while nothing is chosen. */
  placeholder?: string;
  /** Only models that can write titles and commit messages. */
  writes?: boolean;
  disabled?: boolean;
  class?: string;
  onChange: (selection: Selection | null) => void;
}) {
  const models = useModels(() => props.server);
  const chosen = () => {
    const at = props.selection;
    return at ? models().find((model) => keyOf(model) === keyOf(at)) : undefined;
  };
  const options = (): Option[] => {
    const offered = models().filter((model) => !props.writes || model.writes);
    const list: Option[] = offered.map((model) => ({
      value: keyOf(model),
      label: model.name,
      description: model.problem ?? undefined,
      group: model.account,
      disabled: model.problem !== null && model.problem !== undefined,
    }));
    const at = props.selection;
    // Signed out, removed or not known yet: it stays the choice until another is made.
    if (at && !chosen()) list.unshift({ value: keyOf(at), label: at.model, description: "Not offered by any account now" });
    if (props.none) list.unshift({ value: NONE, label: props.none });
    return list;
  };
  return (
    <View class="flex-row flex-wrap items-center gap-2">
      <Combobox
        class={props.class ?? "w-56"}
        accessibilityLabel={props.label}
        placeholder={props.placeholder}
        disabled={props.disabled}
        empty="No model has this name"
        options={options()}
        value={props.selection ? keyOf(props.selection) : props.placeholder ? null : NONE}
        onChange={(value) => {
          if (value === null) return;
          if (value === NONE) return props.onChange(null);
          const model = models().find((item) => keyOf(item) === value);
          if (model) props.onChange({ instanceId: model.instanceId, model: model.model });
        }}
      />
      <If when={props.selection && chosen() && chosen()!.options.length > 0}>
        <Traits model={chosen()!} selection={props.selection!} label={props.label} disabled={props.disabled ?? false} onChange={props.onChange} />
      </If>
    </View>
  );
}

export function ModelRow(props: { entry: Entry; none?: string; writes?: boolean; bound?: Bound }) {
  const { entry } = props;
  const bound = props.bound ?? bind(entry);
  const models = useModels(serverInView);
  const mixed = () => bound.server()?.mixed === true;
  return (
    <SettingRow
      entry={entry}
      bound={bound}
      note={
        !bound.locked() && models().length === 0 ? <Text class="text-xs text-muted-foreground">Sign in to an account under Providers to choose a model.</Text> : null
      }
    >
      <ModelPicker
        server={serverInView()}
        selection={mixed() ? null : (bound.value() as Selection | null)}
        label={entry.title}
        none={props.none}
        writes={props.writes}
        placeholder={mixed() ? "Mixed" : undefined}
        disabled={bound.locked()}
        onChange={bound.set}
      />
    </SettingRow>
  );
}
