import { Text, View } from "nsh";
import { Button as Press, Tab, Tabs as Base } from "nsh/base";
import { cx, focusRing } from "./cx";
import { Icon, type IconName } from "./icon";

export interface TabOption {
  value: string;
  label: string;
  icon?: IconName;
  disabled?: boolean;
}

/**
 * Switches what one area shows. `line` underlines the current tab; `segmented`
 * is the compact pill set for a few settings values.
 */
export function Tabs(props: {
  tabs: readonly TabOption[];
  value: string;
  accessibilityLabel: string;
  variant?: "line" | "segmented";
  class?: string;
  onChange: (value: string) => void;
}) {
  const segmented = () => props.variant === "segmented";
  return (
    <Base
      accessibilityLabel={props.accessibilityLabel}
      class={cx(
        "flex-row",
        segmented() ? "gap-0.5 self-start rounded-lg bg-input/40 p-0.5" : "gap-1 border-b border-border",
        props.class,
      )}
    >
      <Each of={props.tabs} key={(tab) => tab.value}>
        {(tab) => (
          <Tab
            selected={props.value === tab().value}
            disabled={tab().disabled}
            accessibilityLabel={tab().label}
            class={cx(
              "flex-row items-center justify-center gap-1.5 disabled:opacity-64",
              focusRing,
              segmented()
                ? "min-h-6 rounded-md px-2.5 text-xs text-muted-foreground hover:text-foreground selected:bg-input/72 selected:text-foreground"
                : "min-h-8 border-b-2 border-transparent px-2.5 text-sm text-muted-foreground hover:text-foreground selected:border-primary selected:text-foreground",
            )}
            onPress={() => props.onChange(tab().value)}
          >
            {tab().icon ? <Icon name={tab().icon!} size="sm" tone={props.value === tab().value ? "foreground" : "muted"} /> : null}
            <Text class="font-medium truncate">
              {tab().label}
            </Text>
          </Tab>
        )}
      </Each>
      <View />
    </Base>
  );
}

export interface DocumentTab {
  id: string;
  label: string;
  icon?: IconName;
}

/** Open things side by side in one area, each closable, as in the right panel. */
export function DocumentTabs(props: {
  tabs: readonly DocumentTab[];
  active: string | null;
  accessibilityLabel: string;
  class?: string;
  onActivate: (id: string) => void;
  onClose: (id: string) => void;
}) {
  return (
    <Base accessibilityLabel={props.accessibilityLabel} class={cx("min-w-0 shrink flex-row items-center gap-1 overflow-hidden", props.class)}>
      <Each of={props.tabs} key={(tab) => tab.id}>
        {(tab) => (
          <View
            class={cx(
              "min-h-7 min-w-0 shrink flex-row items-center rounded-md",
              props.active === tab().id ? "bg-accent" : "hover:bg-accent",
            )}
          >
            <Tab
              selected={props.active === tab().id}
              accessibilityLabel={tab().label}
              class={cx("min-h-7 min-w-0 shrink flex-row items-center gap-1.5 rounded-md pl-2 pr-1", focusRing)}
              onPress={() => props.onActivate(tab().id)}
            >
              {tab().icon ? <Icon name={tab().icon!} size="sm" tone={props.active === tab().id ? "foreground" : "muted"} /> : null}
              <Text class={cx("max-w-40 truncate text-xs font-medium", props.active === tab().id ? "text-foreground" : "text-muted-foreground")}>
                {tab().label}
              </Text>
            </Tab>
            <Press
              accessibilityLabel={`Close ${tab().label}`}
              class={cx("mr-0.5 size-5 items-center justify-center rounded-sm hover:bg-accent", focusRing)}
              onPress={() => props.onClose(tab().id)}
            >
              <Icon name="x" size="xs" />
            </Press>
          </View>
        )}
      </Each>
    </Base>
  );
}

/** The same tab as a line of a list; put them in a `tablist`. */
export function DocumentTabRow(props: {
  label: string;
  icon?: IconName;
  selected: boolean;
  onPress: () => void;
  onClose: () => void;
}) {
  return (
    <View class={cx("min-h-7 min-w-0 flex-row items-center rounded-md", props.selected ? "bg-accent" : "hover:bg-accent")}>
      <Tab
        selected={props.selected}
        accessibilityLabel={props.label}
        class={cx("min-h-7 min-w-0 flex-1 flex-row items-center gap-1.5 rounded-md pl-2 pr-1", focusRing)}
        onPress={() => props.onPress()}
      >
        <If when={props.icon}>{(icon) => <Icon name={icon()} size="sm" tone={props.selected ? "foreground" : "muted"} />}</If>
        <Text class={cx("min-w-0 flex-1 truncate text-xs font-medium", props.selected ? "text-foreground" : "text-muted-foreground")}>{props.label}</Text>
      </Tab>
      <Press accessibilityLabel={`Close ${props.label}`} class={cx("mr-0.5 size-5 items-center justify-center rounded-sm hover:bg-accent", focusRing)} onPress={() => props.onClose()}>
        <Icon name="x" size="xs" />
      </Press>
    </View>
  );
}
