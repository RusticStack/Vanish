import { Text, View } from "nsh";
import { Command, Dialog as Base } from "nsh/base";
import { cx } from "./cx";
import { Icon, type IconName } from "./icon";
import { Kbd } from "./kbd";

export interface PaletteItem {
  id: string;
  label: string;
  /** Quiet text after the label. */
  detail?: string;
  icon?: IconName;
  group?: string;
  keywords?: string[];
  /** A keystroke, shown as key caps. */
  keys?: string;
  /** Leads to another page of the palette. */
  more?: boolean;
}

function Hint(props: { keys: string[]; text: string }) {
  return (
    <View class="flex-row items-center gap-1.5">
      <Each of={props.keys} key={(k) => k}>
        {(k) => <Kbd label={k()} />}
      </Each>
      <Text class="text-xs text-muted-foreground">{props.text}</Text>
    </View>
  );
}

/** A search box over a list of things to do, in the middle of the window. */
export function CommandPalette(props: {
  open: boolean;
  items: readonly PaletteItem[];
  placeholder: string;
  onSelect: (id: string) => void;
  onClose: () => void;
}) {
  const find = (id: string) => props.items.find((item) => item.id === id);
  return (
    <Base
      open={props.open}
      onOpenChange={(event) => {
        if (!event.open) props.onClose();
      }}
      animation="fade"
      accessibilityLabel="Command palette"
      backdropClass="bg-backdrop"
      class="mx-auto mb-auto mt-[12%] w-144 max-w-[92%] overflow-hidden rounded-2xl border border-border bg-popover shadow-dialog"
    >
      <Command
        items={props.items.map((item) => ({
          id: item.id,
          label: item.label,
          group: item.group,
          keywords: item.detail ? [...(item.keywords ?? []), item.detail] : item.keywords,
          shortcut: item.keys,
        }))}
        autoFocus
        placeholder={props.placeholder}
        accessibilityLabel="Commands"
        class="max-h-105"
        separator={false}
        searchBarClass="min-h-12 flex-row items-center gap-2 px-4"
        searchClass="min-w-0 flex-1 text-sm text-foreground placeholder:text-muted-foreground"
        searchPrefix={<Icon name="search" />}
        listClass="max-h-80 px-2 pb-2"
        groupClass="px-2 pb-1 pt-2 text-xs font-medium text-muted-foreground"
        itemClass={cx("min-h-8 flex-row items-center rounded-md px-2 focus:bg-accent selected:bg-accent")}
        renderItem={(entry) => {
          const item = find(entry.id);
          return (
            <View class="min-w-0 flex-1 flex-row items-center gap-2">
              <If when={item?.icon}>{(icon) => <Icon name={icon()} />}</If>
              <Text class="shrink-0 text-sm text-popover-foreground truncate">
                {entry.label}
              </Text>
              <Text class="min-w-0 flex-1 text-xs text-muted-foreground truncate">
                {item?.detail ?? ""}
              </Text>
              <If when={item?.keys}>{(keys) => <Kbd keys={keys()} />}</If>
              <If when={item?.more}>
                <Icon name="chevron-right" size="sm" />
              </If>
            </View>
          );
        }}
        empty={<Text class="px-4 py-6 text-center text-sm text-muted-foreground">No matching commands, projects or threads.</Text>}
        footer={
          <View class="flex-row items-center gap-4 border-t border-border bg-muted px-4 py-2">
            <Hint keys={["↑", "↓"]} text="Navigate" />
            <Hint keys={["Enter"]} text="Select" />
            <Hint keys={["Esc"]} text="Close" />
          </View>
        }
        onSelect={(event) => props.onSelect(event.id)}
        onCancel={() => props.onClose()}
      />
    </Base>
  );
}
