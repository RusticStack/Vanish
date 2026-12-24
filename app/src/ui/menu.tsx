import { signal, Text, View, type JSX } from "nsh";
import { ContextMenu as BaseContext, Menu as Base, MenuItem as BaseItem, MenuSeparator as BaseSeparator, Submenu as BaseSubmenu } from "nsh/base";
import { cx, popupFrom, popupMargin, popupSheet, popupSurface, popupTransition, sheetGrabber } from "./cx";
import { onPhone, phone } from "./form";
import { Icon, type IconName } from "./icon";
import { Kbd } from "./kbd";
import { tooltip } from "./tooltip";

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
      /** Why it is disabled, shown beside it. */
      reason?: string;
      /** A second line under the label. */
      below?: string;
      /** Makes it a submenu. */
      items?: readonly MenuEntry[];
      onSelect?: () => void;
    }
  /** A line that says something and does nothing. */
  | { note: string; tone?: "warning" | "destructive" }
  | "separator"
  | false
  | null
  | undefined;

/** Counts the menus that opened, for the hover cards that give way to them. */
export const menusOpened = signal(0);
const counted = (open: boolean) => open && menusOpened.update((count) => count + 1);

const popup = onPhone() ? popupSheet : cx(popupSurface, popupTransition, "min-w-40 p-1");
/** On a phone every menu is a sheet at the bottom. */
const sheet = onPhone() ? { presentation: "sheet" as const, backdropClass: "bg-backdrop", grabber: true, grabberClass: sheetGrabber } : {};
const row = cx(
  "flex-row items-center rounded-sm hover:bg-accent focus:bg-accent disabled:opacity-64 group",
  onPhone() ? "min-h-12 gap-3 rounded-lg px-3 py-2 active:bg-accent" : "min-h-7 gap-2 px-2 py-1",
);

type Action = Extract<MenuEntry, { label: string }>;

const noteTones = { warning: "text-warning-foreground", destructive: "text-destructive-foreground" };

function Line(props: { entry: Action; submenu?: boolean }) {
  return (
    <View class={cx("min-w-0 flex-1 flex-row items-center gap-2", phone("gap-3"))}>
      {props.entry.mark?.()}
      <If when={props.entry.icon}>{(icon) => <Icon name={icon()} tone={props.entry.destructive ? "destructive" : "muted"} />}</If>
      <View class="min-w-0 flex-1">
        <Text class={cx("truncate", onPhone() ? "text-base" : "text-sm", props.entry.destructive ? "text-destructive-foreground" : "text-popover-foreground")}>
          {props.entry.label}
        </Text>
        <If when={props.entry.below}>{(below) => <Text class="truncate text-xs text-muted-foreground">{below()}</Text>}</If>
      </View>
      <If when={props.entry.detail}>{(detail) => <Text class="shrink-0 text-xs text-muted-foreground">{detail()}</Text>}</If>
      <If when={onPhone() ? undefined : props.entry.keys}>{(keys) => <Kbd keys={keys()} />}</If>
      <If when={onPhone() ? undefined : props.entry.shortcut}>{(shortcut) => <Kbd label={shortcut()} />}</If>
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
    if ("note" in entry) return <Text class={cx(onPhone() ? "px-3 py-2 text-sm" : "max-w-64 px-2 py-1.5 text-xs", entry.tone ? noteTones[entry.tone] : "text-muted-foreground")}>{entry.note}</Text>;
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
        accessibilityLabel={entry.below ? `${entry.label}, ${entry.below}` : entry.label}
        accessibilityDescription={entry.disabled ? entry.reason : undefined}
        tooltip={entry.disabled && entry.reason ? tooltip(entry.reason, undefined, "left") : undefined}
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
      {...sheet}
      trigger={props.trigger}
      open={props.open ?? null}
      align={props.align ?? "start"}
      placement={props.placement ?? "bottom"}
      offset={4}
      margin={popupMargin}
      popupClass={cx(popup, props.class)}
      popupStartingClass={popupFrom}
      popupEndingClass="opacity-0"
      onOpenChange={(event) => {
        counted(event.open);
        props.onOpenChange?.(event.open);
      }}
    >
      {entries(props.items)}
    </Base>
  );
}

/** The same actions on a right click (or the menu key) of what it wraps. */
export function ContextMenu(props: { trigger: JSX.Element; items: readonly MenuEntry[]; disabled?: boolean; class?: string }) {
  return (
    <BaseContext
      {...sheet}
      class={props.class}
      trigger={props.trigger}
      disabled={props.disabled}
      margin={popupMargin}
      popupClass={popup}
      popupStartingClass={popupFrom}
      popupEndingClass="opacity-0"
      onOpenChange={(event) => counted(event.open)}
    >
      {entries(props.items)}
    </BaseContext>
  );
}
