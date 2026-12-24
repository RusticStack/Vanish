import { Text, View, type JSX } from "nsh";
import { Radio as Base, RadioGroup as Group } from "nsh/base";
import { cx, focusRing } from "./cx";
import { Icon } from "./icon";

export interface Choice {
  value: string;
  label: string;
  description?: string;
  leading?: JSX.Element;
}

/** One of a few, each as a card with its mark. They stand side by side while there is room. */
export function ChoiceCards(props: { options: readonly Choice[]; value: string; accessibilityLabel: string; disabled?: boolean; class?: string; onChange: (value: string) => void }) {
  return (
    <Group accessibilityLabel={props.accessibilityLabel} class={cx("flex-row flex-wrap gap-2", props.class)}>
      <Each of={props.options} key={(option) => option.value}>
        {(option) => (
          <Base
            checked={props.value === option().value}
            disabled={props.disabled}
            accessibilityLabel={option().label}
            class={cx(
              "min-h-12 min-w-36 flex-1 flex-row items-center gap-2.5 rounded-lg border px-3 py-2 disabled:opacity-64",
              props.value === option().value ? "border-primary bg-primary/15" : "border-border bg-card hover:bg-accent",
              focusRing,
            )}
            onChange={(event) => {
              if (event.checked) props.onChange(option().value);
            }}
          >
            {option().leading}
            <View class="min-w-0 flex-1">
              <Text class="text-sm font-medium text-foreground truncate">{option().label}</Text>
              <If when={option().description}>{(description) => <Text class="text-xs text-muted-foreground truncate">{description()}</Text>}</If>
            </View>
            <Icon name="check" size="sm" tone="foreground" class={props.value === option().value ? "" : "opacity-0"} />
          </Base>
        )}
      </Each>
    </Group>
  );
}
