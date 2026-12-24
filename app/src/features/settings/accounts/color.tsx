// The color that tells accounts of one provider apart. It is the owner's data, not a theme color,
// and a name always stands beside it.
import { signal, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { Button, cx, focusRing, Icon, Input, Popover, ProviderIcon, tooltip, type IconSize } from "../../../ui";
import type { Provider } from "../../../shell/api";

const swatches = [
  { name: "Red", value: "#ef4444" },
  { name: "Orange", value: "#f97316" },
  { name: "Yellow", value: "#eab308" },
  { name: "Green", value: "#22c55e" },
  { name: "Teal", value: "#14b8a6" },
  { name: "Blue", value: "#3b82f6" },
  { name: "Violet", value: "#a855f7" },
  { name: "Pink", value: "#ec4899" },
];

/** "#abc" and "abcdef" become "#aabbcc" and "#abcdef"; anything else is null. */
export function readColor(text: string): string | null {
  const hex = text.trim().replace(/^#/, "").toLowerCase();
  if (/^[0-9a-f]{6}$/.test(hex)) return `#${hex}`;
  return /^[0-9a-f]{3}$/.test(hex) ? `#${[...hex].map((digit) => digit + digit).join("")}` : null;
}

const colorName = (color: string) => swatches.find((swatch) => swatch.value === color)?.name ?? color;

/** The provider's mark with the account's color at its corner. */
export function AccountIcon(props: { provider: Provider; color: string | null; size?: IconSize; dimmed?: boolean }) {
  return (
    <View class={cx("shrink-0", props.dimmed && "opacity-64")} accessibilityElementsHidden>
      <ProviderIcon provider={props.provider} size={props.size ?? "lg"} />
      <If when={props.color}>{(color) => <View class="absolute -right-0.5 -bottom-0.5 size-2 rounded-full border border-background" style={{ backgroundColor: color() }} />}</If>
    </View>
  );
}

export function ColorPicker(props: { value: string | null; name: string; onChange: (color: string | null) => void }) {
  const open = signal(false);
  const text = signal("");
  const wrong = signal(false);
  const choose = (color: string | null) => {
    open.set(false);
    props.onChange(color);
  };
  const submit = () => {
    const color = readColor(text());
    wrong.set(color === null);
    if (color) choose(color);
  };
  return (
    <Popover
      width="sm"
      align="end"
      padding="compact"
      open={open()}
      onOpenChange={(next) => {
        open.set(next);
        text.set(props.value ?? "");
        wrong.set(false);
      }}
      trigger={
        <Button size="icon-sm" variant="ghost-muted" icon={props.value ? undefined : "palette"} accessibilityLabel={props.value ? `Color of ${props.name}: ${colorName(props.value)}` : `Choose a color for ${props.name}`} hint={props.value ? "Change color" : "Choose color"}>
          <If when={props.value}>{(color) => <View class="size-3.5 rounded-full border border-border" style={{ backgroundColor: color() }} />}</If>
        </Button>
      }
    >
      <View class="gap-2 py-1">
        <View class="flex-row flex-wrap gap-1.5" role="group" accessibilityLabel="Colors">
          <Each of={swatches} key={(swatch) => swatch.value}>
            {(swatch) => (
              <Press
                class={cx("size-6 items-center justify-center rounded-full", focusRing)}
                accessibilityLabel={swatch().name}
                selected={props.value === swatch().value}
                tooltip={tooltip(swatch().name)}
                style={{ backgroundColor: swatch().value }}
                onPress={() => choose(swatch().value)}
              >
                <If when={props.value === swatch().value}><Icon name="check" size="sm" tone="white" /></If>
              </Press>
            )}
          </Each>
        </View>
        <View class="flex-row gap-1.5">
          <Input class="min-w-0 flex-1" size="compact" accessibilityLabel="Color as hex" placeholder="#22c55e" value={text()} onChange={text.set} onSubmit={submit} invalid={wrong()} />
          <Button size="compact" variant="outline" label="Set" onPress={submit} />
        </View>
        <If when={wrong()}><Text class="text-xs text-destructive-foreground">Enter six hex digits, such as #22c55e.</Text></If>
        <If when={props.value}><Button size="compact" variant="ghost-muted" label="No color" onPress={() => choose(null)} /></If>
      </View>
    </Popover>
  );
}
