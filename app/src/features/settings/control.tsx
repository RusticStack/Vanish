// The control of a setting that the catalogue describes.
import { signal, Text, untracked, View } from "nsh";
import { Button, focusKeys, Input, onPhone, Select, Slider, Switch } from "../../ui";
import type { Bound } from "./bound";
import type { Choice, Entry } from "./catalogue/types";

const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b);

export function ChoiceControl(props: { label: string; choices: readonly Choice[]; bound: Bound }) {
  const mixed = () => props.bound.server()?.mixed === true;
  const at = () => (mixed() ? -1 : props.choices.findIndex((choice) => same(choice.value, props.bound.value())));
  return (
    <Select
      class={onPhone() || props.choices.some((choice) => choice.label.length > 18) ? "w-60" : "w-48"}
      accessibilityLabel={props.label}
      disabled={props.bound.locked()}
      placeholder={mixed() ? "Mixed" : undefined}
      options={props.choices.map((choice, index) => ({ value: String(index), label: choice.label, description: choice.description }))}
      value={at() < 0 ? null : String(at())}
      onChange={(index) => props.bound.set(props.choices[Number(index)]!.value)}
    />
  );
}

/** A whole number with buttons around it. What is typed counts on Enter or when the field is left. */
export function NumberControl(props: {
  label: string;
  value: number | null;
  min: number;
  max: number;
  unit: string;
  disabled?: boolean;
  onChange: (value: number) => void;
}) {
  const typed = signal<string | null>(null);
  const change = (to: number) => {
    const value = Math.min(props.max, Math.max(props.min, to));
    if (value !== props.value) props.onChange(value);
  };
  /** What is typed and not saved yet. */
  const take = () => {
    const text = untracked(typed)?.trim() ?? "";
    typed.set(null);
    return /^\d+$/.test(text) ? Number(text) : null;
  };
  const step = (by: number) => !props.disabled && change((take() ?? props.value ?? props.min) + by);
  const commit = () => {
    const value = take();
    if (value !== null) change(value);
  };
  return (
    <View class="flex-row items-center gap-1" {...focusKeys({ up: () => step(1), down: () => step(-1) }, { repeat: true })}>
      <Button
        variant="outline"
        size="icon-sm"
        icon="minus"
        accessibilityLabel={`Decrease ${props.label}`}
        disabled={props.disabled || (props.value ?? props.min) <= props.min}
        onPress={() => step(-1)}
      />
      <Input
        class="w-14"
        size="sm"
        accessibilityLabel={props.unit ? `${props.label} in ${props.unit}` : `${props.label}: amount`}
        disabled={props.disabled}
        placeholder={props.value === null ? "Mixed" : undefined}
        value={typed() ?? (props.value === null ? "" : String(props.value))}
        onChange={typed.set}
        onSubmit={commit}
        onBlur={commit}
        onKeyDown={(key) => {
          if (key === "Escape") typed.set(null);
        }}
      />
      <Button
        variant="outline"
        size="icon-sm"
        icon="plus"
        accessibilityLabel={`Increase ${props.label}`}
        disabled={props.disabled || (props.value ?? props.min) >= props.max}
        onPress={() => step(1)}
      />
      <If when={props.unit}><Text class="min-w-8 text-xs text-muted-foreground">{props.unit}</Text></If>
    </View>
  );
}

/** A time of day, "HH:MM". Anything that is no time is put back. */
export function TimeInput(props: { label: string; value: string; disabled?: boolean; onChange: (time: string) => void }) {
  const typed = signal<string | null>(null);
  const read = (text: string) => {
    const match = /^(\d{1,2})[:.]?(\d{2})?$/.exec(text.trim());
    const hours = Number(match?.[1]);
    const minutes = Number(match?.[2] ?? 0);
    return match && hours < 24 && minutes < 60 ? `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}` : null;
  };
  const commit = () => {
    const text = untracked(typed);
    typed.set(null);
    const time = text === null ? null : read(text);
    if (time !== null && time !== props.value) props.onChange(time);
  };
  return (
    <Input
      class="w-18"
      size="sm"
      accessibilityLabel={props.label}
      placeholder="HH:MM"
      disabled={props.disabled}
      invalid={typed() !== null && typed()!.length > 4 && read(typed()!) === null}
      value={typed() ?? props.value}
      onChange={typed.set}
      onSubmit={commit}
      onBlur={commit}
    />
  );
}

/** Text that is saved on Enter or when the field is left, and kept as typed until then. */
export function TextControl(props: { label: string; placeholder: string; lines?: boolean; bound: Bound }) {
  const typed = signal<string | null>(null);
  const mixed = () => props.bound.server()?.mixed === true;
  const saved = () => (mixed() ? "" : String(props.bound.value() ?? ""));
  const commit = () => {
    const text = untracked(typed);
    typed.set(null);
    if (text !== null && text.trim() !== untracked(saved)) props.bound.set(text.trim());
  };
  return (
    <Input
      class={props.lines ? "w-full" : "w-64"}
      multiline={props.lines}
      accessibilityLabel={props.label}
      placeholder={mixed() ? "Mixed. Type to use one text everywhere." : props.placeholder}
      disabled={props.bound.locked()}
      value={typed() ?? saved()}
      onChange={typed.set}
      onSubmit={props.lines ? undefined : commit}
      onBlur={commit}
      onKeyDown={(key) => {
        if (key === "Escape") typed.set(null);
      }}
    />
  );
}

export function Control(props: { entry: Entry; bound: Bound }) {
  const entry = props.entry;
  const bound = props.bound;
  const number = () => (bound.server()?.mixed || typeof bound.value() !== "number" ? null : (bound.value() as number));
  switch (entry.kind) {
    case "switch": {
      const on = "on" in entry ? entry.on : true;
      const off = "off" in entry ? entry.off : false;
      return <Switch checked={same(bound.value(), on)} disabled={bound.locked()} accessibilityLabel={entry.title} onChange={(checked) => bound.set(checked ? on : off)} />;
    }
    case "choice":
      return <ChoiceControl label={entry.title} choices={entry.choices} bound={bound} />;
    case "slider":
      return (
        <View class="w-48 flex-row items-center gap-3">
          <Slider
            class="flex-1"
            accessibilityLabel={entry.title}
            min={entry.min}
            max={entry.max}
            step={entry.step}
            value={bound.value() as number}
            disabled={bound.locked()}
            onChange={bound.set}
          />
          <Text class="min-w-10 text-right text-xs text-muted-foreground">{`${bound.value()}${entry.unit}`}</Text>
        </View>
      );
    case "days":
      return (
        <View class="flex-row items-center gap-3">
          <If when={bound.value() !== null}>
            <NumberControl label={entry.title} unit="days" min={entry.min} max={entry.max} value={number()} disabled={bound.locked()} onChange={bound.set} />
          </If>
          <Switch
            checked={bound.value() !== null}
            disabled={bound.locked()}
            accessibilityLabel={entry.title}
            onChange={(checked) => bound.set(checked ? entry.start : null)}
          />
        </View>
      );
    case "number":
      return <NumberControl label={entry.title} unit={entry.unit} min={entry.min} max={entry.max} value={number()} disabled={bound.locked()} onChange={bound.set} />;
    case "text":
      return <TextControl label={entry.title} placeholder={entry.placeholder} lines={entry.lines} bound={bound} />;
    case "custom":
      return null;
  }
}
