import { computed, Text, View, type JSX } from "nsh";
import { Command, Dialog as Base, type CommandItem } from "nsh/base";
import { Button } from "./button";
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
  /** Drawn in the place of the icon. */
  mark?: () => JSX.Element;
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

/** Leads back to the page before, in the place of the search icon. */
function Back(props: { onPress: () => void }) {
  return <Button variant="ghost-muted" size="icon-xs" icon="arrow-left" class="-ml-1.5" accessibilityLabel="Back" hint="Back" onPress={() => props.onPress()} />;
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

/** A search the app answers itself, in the place and look of the command palette. */
export function SearchPalette(props: {
  open: boolean;
  title: string;
  /** What screen readers call the field; the placeholder otherwise. */
  label?: string;
  placeholder: string;
  query: string;
  onQueryChange: (query: string) => void;
  items: readonly CommandItem[];
  /** A search is under way; what was found before stays meanwhile. */
  loading?: boolean;
  disabled?: boolean;
  /** One line above what was found. */
  status?: JSX.Element;
  /** Buttons at the end of the search field. */
  options?: JSX.Element;
  /** Said when nothing is listed. */
  empty: string;
  /** What Enter does. */
  action: string;
  wide?: boolean;
  renderItem: (id: string) => JSX.Element;
  renderGroup?: (heading: string) => JSX.Element;
  onSelect: (id: string) => void;
  onClose: () => void;
  /** There is a page before this one: Escape and Backspace lead to it while nothing is typed. */
  onBack?: () => void;
}) {
  return (
    <Base
      open={props.open}
      onOpenChange={(event) => {
        if (!event.open) props.onClose();
      }}
      animation="fade"
      accessibilityLabel={props.title}
      backdropClass="bg-backdrop"
      class={cx("mx-auto mb-auto mt-[8%] max-h-[80%] max-w-[92%] overflow-hidden rounded-2xl border border-border bg-popover shadow-dialog", props.wide ? "w-192" : "w-144")}
    >
      <View
        class="min-h-0 shrink"
        onKeyDown={(event) => {
          if (event.key === "Backspace" && props.query === "") props.onBack?.();
        }}
      >
        <Command
          items={[...props.items]}
          query={props.query}
          onQueryChange={(event) => props.onQueryChange(event.query)}
          filterable={false}
          loading={props.loading}
          autoFocus
          placeholder={props.placeholder}
          accessibilityLabel="Results"
          searchAccessibilityLabel={props.label ?? props.placeholder}
          class="min-h-0 shrink"
          separator={false}
          searchBarClass="min-h-12 flex-row items-center gap-2 px-4"
          searchClass="min-w-0 flex-1 text-sm text-foreground placeholder:text-muted-foreground"
          searchPrefix={<If when={props.onBack} else={<Icon name="search" />}>{(back) => <Back onPress={() => back()()} />}</If>}
          searchSuffix={
            <View class="flex-row items-center gap-1">
              <If when={props.loading}>
                <Spinner size="sm" tone="muted" label="Searching" />
              </If>
              {props.options}
            </View>
          }
          listClass="max-h-120 px-2 pb-2"
          groupClass="px-2 pb-1 pt-2 text-xs font-medium text-muted-foreground"
          itemClass="min-h-7 flex-row items-center rounded-md px-2 focus:bg-accent"
          renderItem={(entry) => props.renderItem(entry.id)}
          renderGroup={props.renderGroup ? (group) => props.renderGroup!(group.heading) : undefined}
          empty={<Text class="px-4 py-6 text-center text-sm text-muted-foreground">{props.empty}</Text>}
          footer={
            <View>
              {props.status}
              <View class="flex-row items-center gap-4 border-t border-border bg-muted px-4 py-2">
                <Hint keys={["↑", "↓"]} text="Navigate" />
                <Hint keys={["Enter"]} text={props.action} />
                <Hint keys={["Esc"]} text={props.onBack ? "Back" : "Close"} />
              </View>
            </View>
          }
          onSelect={(event) => props.onSelect(event.id)}
          onCancel={() => (props.onBack ?? props.onClose)()}
        />
      </View>
    </Base>
  );
}

/** A search over things to do. It shows `items` as they are: the caller keeps the query and finds
 *  what belongs to it. */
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
  onBack?: () => void;
}) {
  const byId = computed(() => new Map(props.items.map((item) => [item.id, item])));
  return (
    <SearchPalette
      open={props.open}
      title="Command palette"
      label="Commands"
      placeholder={props.placeholder}
      query={props.query}
      onQueryChange={props.onQueryChange}
      items={props.items.map((item) => ({ id: item.id, label: item.label, group: item.group, shortcut: item.keys }))}
      loading={props.searching}
      empty="Nothing matches."
      action="Select"
      onSelect={props.onSelect}
      onClose={props.onClose}
      onBack={props.onBack}
      renderItem={(id) => {
        const item = () => byId().get(id);
        return (
          <View class="min-w-0 flex-1 py-1">
            <View class="min-w-0 flex-row items-center gap-2">
              <If when={item()?.mark}>{(mark) => mark()()}</If>
              <If when={item()?.icon} else={<If when={!item()?.mark}><View class="size-4 shrink-0" /></If>}>{(icon) => <Icon name={icon()} />}</If>
              <Text class="min-w-0 shrink truncate text-sm text-popover-foreground">{item()?.label ?? ""}</Text>
              <Text class="min-w-20 flex-1 truncate text-xs text-muted-foreground">{item()?.detail ?? ""}</Text>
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
    />
  );
}
