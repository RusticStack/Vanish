// The choices of every snooze menu, one line each.
import { Text, View } from "nsh";
import { Button, Select } from "../../ui";
import { bind } from "./bound";
import type { Entry } from "./catalogue/types";
import { NumberControl, TimeInput } from "./control";
import { SettingRow } from "./row";
import { addPreset, days, problems, splitMinutes, units, type SnoozePreset, type Unit } from "./snooze";

const MOST = 8;
const MONTH = 30 * 24 * 60;

function Line(props: { preset: SnoozePreset; index: number; problem: string | null; disabled: boolean; onChange: (preset: SnoozePreset) => void; onRemove: () => void }) {
  const name = () => `Snooze option ${props.index + 1}`;
  const length = () => (props.preset.kind === "after" ? splitMinutes(props.preset.minutes) : null);
  return (
    <View class="flex-row flex-wrap items-center gap-2" role="group" accessibilityLabel={name()}>
      <Select
        class="w-36"
        size="compact"
        accessibilityLabel={`${name()}: when`}
        disabled={props.disabled}
        options={[{ value: "after", label: "In" }, ...days.map((day) => ({ value: day.id, label: day.label }))]}
        value={props.preset.kind === "after" ? "after" : props.preset.day}
        onChange={(when) => {
          if (when === "after") return props.onChange({ kind: "after", minutes: 60 });
          props.onChange({ kind: "at", day: when as (typeof days)[number]["id"], time: props.preset.kind === "at" ? props.preset.time : "09:00" });
        }}
      />
      <If
        when={length()}
        else={
          <View class="flex-row items-center gap-2">
            <Text class="text-sm text-muted-foreground">at</Text>
            <TimeInput
              label={`${name()}: time`}
              disabled={props.disabled}
              value={props.preset.kind === "at" ? props.preset.time : ""}
              onChange={(time) => {
                if (props.preset.kind === "at") props.onChange({ ...props.preset, time });
              }}
            />
          </View>
        }
      >
        <View class="flex-row items-center gap-1">
          <NumberControl
            label={name()}
            unit=""
            min={1}
            max={Math.floor(MONTH / units[length()!.unit])}
            value={length()!.amount}
            disabled={props.disabled}
            onChange={(amount) => props.onChange({ kind: "after", minutes: amount * units[length()!.unit] })}
          />
          <Select
            class="w-26 min-w-26"
            size="compact"
            accessibilityLabel={`${name()}: unit`}
            disabled={props.disabled}
            options={Object.keys(units).map((unit) => ({ value: unit, label: length()!.amount === 1 ? unit.slice(0, -1) : unit }))}
            value={length()!.unit}
            onChange={(unit) => props.onChange({ kind: "after", minutes: Math.min(MONTH, length()!.amount * units[unit as Unit]) })}
          />
        </View>
      </If>
      <Text class="min-w-0 flex-1 text-xs text-muted-foreground truncate">{props.problem ?? ""}</Text>
      <Button variant="ghost-muted" size="icon-sm" icon="x" accessibilityLabel={`Remove ${name().toLowerCase()}`} disabled={props.disabled} onPress={props.onRemove} />
    </View>
  );
}

export function SnoozeRow(props: { entry: Entry }) {
  const bound = bind(props.entry);
  const presets = () => (bound.value() as SnoozePreset[] | null) ?? [];
  const notes = () => problems(presets(), new Date());
  return (
    <SettingRow
      entry={props.entry}
      bound={bound}
      below={
        <View class="gap-2">
          <Each of={presets()} key={(_, index) => index}>
            {(preset, index) => (
              <Line
                preset={preset()}
                index={index()}
                problem={notes()[index()] ?? null}
                disabled={bound.locked()}
                onChange={(next) => bound.set(presets().map((item, at) => (at === index() ? next : item)))}
                onRemove={() => bound.set(presets().filter((_, at) => at !== index()))}
              />
            )}
          </Each>
          <If when={presets().length === 0 && !bound.locked()}><Text class="text-sm text-muted-foreground">Snooze menus offer only a time of your choice.</Text></If>
        </View>
      }
    >
      <Button variant="outline" size="sm" icon="plus" label="Add option" disabled={bound.locked() || presets().length >= MOST} onPress={() => bound.set(addPreset(presets()))} />
    </SettingRow>
  );
}
