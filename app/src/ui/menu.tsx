import { Text, View, type JSX } from "nsh";
import { ContextMenu as BaseContext, Menu as Base, MenuItem as BaseItem, MenuSeparator as BaseSeparator, Submenu as BaseSubmenu } from "nsh/base";
import { cx, popupFrom, popupSurface, popupTransition } from "./cx";
import { Icon, type IconName } from "./icon";
import { Kbd } from "./kbd";

/** One line of a menu. `"separator"` draws a rule; `false` and `null` are left out. */
export type MenuEntry =
  | {
      label: string;
      icon?: IconName;
      /** A picture in the icon's place. */
      mark?: () => JSX.Element;
      /** A keystroke shown at the end (`"mod+k"`), or the label as it is. */
      keys?: string;
      shortcut?: string;
      /** Muted text at the end: a time, a folder. */
      detail?: string;
      checked?: boolean;
      destructive?: boolean;
      disabled?: boolean;
      /** Makes it a submenu. */
      items?: readonly MenuEntry[];
      onSelect?: () => void;
    }
  | "separator"
  | false
  | null
  | undefined;

const popup = cx(popupSurface, popupTransition, "min-w-40 p-1");
const row =
  "min-h-7 flex-row items-center gap-2 rounded-sm px-2 py-1 hover:bg-accent focus:bg-accent disabled:opacity-64 group";

function Line(props: { entry: Exclude<MenuEntry, "separator" | false | null | undefined>; submenu?: boolean }) {
  return (
    <View class="min-w-0 flex-1 flex-row items-center gap-2">
      {props.entry.mark?.()}
      <If when={props.entry.icon}>{(icon) => <Icon name={icon()} tone={props.entry.destructive ? "destructive" : "muted"} />}</If>
      <Text
        class={cx("truncate", "min-w-0 flex-1 text-sm", props.entry.destructive ? "text-destructive-foreground" : "text-popover-foreground")}
      >
        {props.entry.label}
      </Text>
      <If when={props.entry.detail}>{(detail) => <Text class="shrink-0 text-xs text-muted-foreground">{detail()}</Text>}</If>
      <If when={props.entry.keys}>{(keys) => <Kbd keys={keys()} />}</If>
      <If when={props.entry.shortcut}>{(shortcut) => <Kbd label={shortcut()} />}</If>
      <If when={props.submenu}>
        <Icon name="chevron-right" size="sm" />
      </If>
      <If when={props.entry.checked}>
        <Icon name="check" size="sm" tone="foreground" />
      </If>
    </View>
  );
}

function entries(items: readonly MenuEntry[]): JSX.Element {
  return items.map((entry) => {
    if (!entry) return null;
    if (entry === "separator") return <BaseSeparator class="mx-2 my-1 h-px bg-border" />;
    if (entry.items) {
      return (
        <BaseSubmenu
          disabled={entry.disabled}
          offset={4}
          trigger={
            <View class={row}>
              <Line entry={entry} submenu />
            </View>
          }
        >
          {entries(entry.items)}
        </BaseSubmenu>
      );
    }
    return (
      <BaseItem
        class={row}
        disabled={entry.disabled}
        destructive={entry.destructive}
        checked={entry.checked ?? null}
        accessibilityLabel={entry.label}
        onSelect={() => entry.onSelect?.()}
      >
        <Line entry={entry} />
      </BaseItem>
    );
  });
}

export interface MenuProps {
  /** What opens it: usually a `Button`. */
  trigger: JSX.Element;
  items: readonly MenuEntry[];
  align?: "start" | "center" | "end";
  placement?: "top" | "bottom" | "left" | "right";
  class?: string;
  /** Set it to open the menu from elsewhere, such as a shortcut. */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}

/** A list of actions under its trigger. */
export function Menu(props: MenuProps) {
  return (
    <Base
      trigger={props.trigger}
      open={props.open ?? null}
      align={props.align ?? "start"}
      placement={props.placement ?? "bottom"}
      offset={4}
      popupClass={cx(popup, props.class)}
      popupStartingClass={popupFrom}
      popupEndingClass="opacity-0"
      onOpenChange={(event) => props.onOpenChange?.(event.open)}
    >
      {entries(props.items)}
    </Base>
  );
}

/** The same actions on a right click (or the menu key) of what it wraps. */
export function ContextMenu(props: { trigger: JSX.Element; items: readonly MenuEntry[]; disabled?: boolean; class?: string }) {
  return (
    <BaseContext
      class={props.class}
      trigger={props.trigger}
      disabled={props.disabled}
      popupClass={popup}
      popupStartingClass={popupFrom}
      popupEndingClass="opacity-0"
    >
      {entries(props.items)}
    </BaseContext>
  );
}
