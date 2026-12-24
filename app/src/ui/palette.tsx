import { computed, Text, View } from "nsh";
import { Command, Dialog as Base } from "nsh/base";
import { cx } from "./cx";
import { Icon, type IconName } from "./icon";
import { Kbd } from "./kbd";
import { Spinner } from "./spinner";

export interface PaletteItem {
  id: string;
  label: string;
  /** Quiet text after the label. */
  detail?: string;
  icon?: IconName;
  group?: string;
  /** Other words that lead to it. The caller searches: the palette shows what it is given. */
  keywords?: string[];
  /** Where a message has the query, on a line of its own. */
  excerpt?: readonly { text: string; hit: boolean }[];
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

/** A search box over a list of things to do, in the middle of the window. It shows `items` as they
 *  are: the caller keeps the query and finds what belongs to it. */
export function CommandPalette(props: {
  open: boolean;
  items: readonly PaletteItem[];
  placeholder: string;
  query: string;
  onQueryChange: (query: string) => void;
  /** More may come for this query. */
  searching?: boolean;
  onSelect: (id: string) => void;
  onClose: () => void;
}) {
  const byId = computed(() => new Map(props.items.map((item) => [item.id, item])));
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
          shortcut: item.keys,
        }))}
        filterable={false}
        query={props.query}
        onQueryChange={(event) => props.onQueryChange(event.query)}
        loading={props.searching}
        autoFocus
        placeholder={props.placeholder}
        accessibilityLabel="Commands"
        class="max-h-105"
        separator={false}
        searchBarClass="min-h-12 flex-row items-center gap-2 px-4"
        searchClass="min-w-0 flex-1 text-sm text-foreground placeholder:text-muted-foreground"
        searchPrefix={<Icon name="search" />}
        searchSuffix={<If when={props.searching}><Spinner size="sm" tone="muted" label="Searching" /></If>}
        listClass="max-h-80 px-2 pb-2"
        groupClass="px-2 pb-1 pt-2 text-xs font-medium text-muted-foreground"
        itemClass={cx("min-h-8 flex-row items-center rounded-md px-2 focus:bg-accent selected:bg-accent")}
        renderItem={(entry) => {
          const item = () => byId().get(entry.id);
          return (
            <View class="min-w-0 flex-1 py-1">
              <View class="min-w-0 flex-row items-center gap-2">
                <If when={item()?.icon}>{(icon) => <Icon name={icon()} />}</If>
                <Text class="min-w-0 shrink text-sm text-popover-foreground truncate">{entry.label}</Text>
                <Text class="min-w-20 flex-1 text-xs text-muted-foreground truncate">{item()?.detail ?? ""}</Text>
                <If when={item()?.keys}>{(keys) => <Kbd keys={keys()} />}</If>
                <If when={item()?.more}><Icon name="chevron-right" size="sm" /></If>
              </View>
              <If when={item()?.excerpt}>
                {(parts) => (
                  <Text class="truncate pl-6 text-xs text-muted-foreground">
                    <Each of={parts()} key={(_, index) => index}>
                      {(part) => <Text class={part().hit ? "font-semibold text-foreground" : ""}>{part().text}</Text>}
                    </Each>
                  </Text>
                )}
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
