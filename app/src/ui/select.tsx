import { Text, View } from "nsh";
import { Combobox as BaseCombobox, Select as Base, type SelectEntry } from "nsh/base";
import { cx, focusRing, popupFrom, popupMargin, popupSheet, popupSurface, popupTransition, sheetGrabber } from "./cx";
import { onPhone } from "./form";
import { Icon, type IconName } from "./icon";

export interface Option {
  value: string;
  label: string;
  /** A second line in the list. */
  description?: string;
  icon?: IconName;
  /** Heading the option sits under. */
  group?: string;
  disabled?: boolean;
}

const popup = onPhone() ? popupSheet : cx(popupSurface, popupTransition, "max-h-80 p-1");
const sheet = onPhone() ? { presentation: "sheet" as const, backdropClass: "bg-backdrop", grabber: true, grabberClass: sheetGrabber } : {};
const item = cx(
  "group flex-row items-center text-popover-foreground hover:bg-accent focus:bg-accent disabled:opacity-64",
  onPhone() ? "min-h-12 gap-3 rounded-lg px-3 py-2 text-base active:bg-accent" : "min-h-7 gap-2 rounded-sm px-2 py-1 text-sm",
);
const heading = cx("text-xs font-medium text-muted-foreground", onPhone() ? "px-3 pb-1 pt-3" : "px-2 py-1");

const sizes = onPhone()
  ? { xs: "min-h-9 px-2.5 text-sm", compact: "min-h-10 px-3 text-sm", default: "min-h-12 px-3.5 text-base", lg: "min-h-12 px-3.5 text-base" }
  : { xs: "min-h-6 px-1.5 text-xs", compact: "min-h-7 px-2 text-xs", default: "min-h-8 px-2.5 text-sm", lg: "min-h-9 px-3 text-sm" };

export interface SelectProps {
  options: readonly Option[];
  value: string | null;
  placeholder?: string;
  accessibilityLabel: string;
  size?: keyof typeof sizes;
  variant?: "default" | "ghost";
  disabled?: boolean;
  testID?: string;
  class?: string;
  onChange: (value: string) => void;
}

const items = (options: readonly Option[]) =>
  options.map((option) => ({ value: option.value, title: option.label, group: option.group, disabled: option.disabled }));

function Row(props: { option: Option | undefined; label: string }) {
  return (
    <View class="min-w-0 flex-1 flex-row items-center gap-2">
      <If when={props.option?.icon}>{(icon) => <Icon name={icon()} />}</If>
      <View class="min-w-0 flex-1">
        <Text class={cx("truncate text-popover-foreground", onPhone() ? "text-base" : "text-sm")}>
          {props.label}
        </Text>
        <If when={props.option?.description}>
          {(description) => (
            <Text class="text-xs text-muted-foreground truncate">
              {description()}
            </Text>
          )}
        </If>
      </View>
      <Icon name="check" size="sm" tone="foreground" class="opacity-0 group-selected:opacity-100" />
    </View>
  );
}

/** One value of a short list, shown on its trigger. */
export function Select(props: SelectProps) {
  const chosen = () => props.options.find((option) => option.value === props.value);
  const row = (entry: SelectEntry) => (
    <Row option={props.options.find((option) => option.value === entry.value)} label={entry.title} />
  );
  return (
    <Base
      {...sheet}
      items={items(props.options)}
      value={props.value}
      placeholder={props.placeholder}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel}
      testID={props.testID}
      offset={4}
      margin={popupMargin}
      align="start"
      class={cx(
        "min-w-36 rounded-lg border disabled:opacity-64",
        focusRing,
        props.variant === "ghost" ? "border-transparent hover:bg-accent" : "border-input bg-input/32 hover:bg-input/64",
        sizes[props.size ?? "default"],
        props.class,
      )}
      trigger={
        <View class="h-full flex-1 flex-row items-center gap-2">
          <If when={chosen()?.icon}>{(icon) => <Icon name={icon()} size="sm" />}</If>
          <Text class={cx("truncate", "min-w-0 flex-1", chosen() ? "text-foreground" : "text-muted-foreground")}>
            {chosen()?.label ?? props.placeholder ?? ""}
          </Text>
          <Icon name="chevron-down" size="sm" class="opacity-70" />
        </View>
      }
      popupClass={popup}
      popupStartingClass={popupFrom}
      popupEndingClass="opacity-0"
      itemClass={item}
      groupClass={heading}
      renderItem={row}
      onChange={(event) => {
        if (event.value !== null) props.onChange(event.value);
      }}
    />
  );
}

export interface ComboboxProps {
  options: readonly Option[];
  value: string | null;
  placeholder?: string;
  accessibilityLabel: string;
  disabled?: boolean;
  loading?: boolean;
  empty?: string;
  testID?: string;
  class?: string;
  onChange: (value: string | null) => void;
  onQueryChange?: (query: string) => void;
}

/** One value of a long list, filtered by typing. */
export function Combobox(props: ComboboxProps) {
  return (
    <BaseCombobox
      {...sheet}
      items={items(props.options)}
      value={props.value === null ? [] : [props.value]}
      placeholder={props.placeholder}
      disabled={props.disabled}
      loading={props.loading}
      accessibilityLabel={props.accessibilityLabel}
      testID={props.testID}
      offset={4}
      margin={popupMargin}
      align="start"
      class={cx(
        "min-w-36 flex-row items-center gap-1 rounded-lg border border-input bg-input/32 focus-within:border-ring disabled:opacity-64",
        onPhone() ? "min-h-12 px-3.5" : "min-h-8 px-2.5",
        props.class,
      )}
      inputClass={cx("min-w-0 flex-1 text-foreground placeholder:text-muted-foreground", onPhone() ? "text-base" : "text-sm")}
      triggerButton={<Icon name="chevrons-up-down" size="sm" class="opacity-70" />}
      popupClass={popup}
      popupStartingClass={popupFrom}
      popupEndingClass="opacity-0"
      itemClass={item}
      groupClass={heading}
      renderItem={(entry) => (
        <Row option={props.options.find((option) => option.value === entry.value)} label={entry.title} />
      )}
      empty={<Text class="px-2 py-1.5 text-sm text-muted-foreground">{props.empty ?? "No matches"}</Text>}
      onChange={(event) => props.onChange(event.value[0] ?? null)}
      onQueryChange={(event) => props.onQueryChange?.(event.query)}
    />
  );
}
