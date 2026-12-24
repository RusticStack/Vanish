import { Text, View, type JSX } from "nsh";
import { Button as Base, Tree as BaseTree, type TreeItem } from "nsh/base";
import { cx, focusRing } from "./cx";
import { onPhone, phone } from "./form";
import { Icon, type IconName } from "./icon";

export interface ListRowProps {
  title: string;
  subtitle?: string;
  icon?: IconName;
  /** Content before the title, instead of `icon`. */
  leading?: JSX.Element;
  /** Content at the end: a time, a badge, a button. */
  trailing?: JSX.Element;
  selected?: boolean;
  size?: "compact" | "default";
  /** Rows of the app sidebar use its own hover and selection fills. */
  surface?: "default" | "sidebar";
  accessibilityLabel?: string;
  testID?: string;
  class?: string;
  onPress?: () => void;
}

/** One line of a list. It keeps no state, so a `List` can reuse it. */
export function ListRow(props: ListRowProps) {
  const sidebar = () => props.surface === "sidebar";
  return (
    <Base
      class={cx(
        "flex-row items-center",
        onPhone() ? "min-h-12 gap-3 rounded-lg px-3 py-2 active:bg-accent" : cx("gap-2 rounded-md px-2.5", props.size === "compact" ? "min-h-7 py-0.5" : "min-h-8 py-1"),
        sidebar() ? "text-sidebar-foreground hover:bg-sidebar-hover selected:bg-sidebar-selected" : "text-foreground hover:bg-accent selected:bg-accent",
        focusRing,
        props.class,
      )}
      selected={props.selected}
      accessibilityLabel={props.accessibilityLabel ?? props.title}
      testID={props.testID}
      onPress={() => props.onPress?.()}
    >
      {props.leading}
      <If when={props.leading ? undefined : props.icon}>{(icon) => <Icon name={icon()} tone={sidebar() ? "sidebar-muted" : "muted"} />}</If>
      <View class="min-w-0 flex-1">
        <Text class={cx("truncate", onPhone() ? "text-base" : "text-sm")}>
          {props.title}
        </Text>
        <If when={props.subtitle}>
          {(subtitle) => (
            <Text class={cx("truncate", "text-xs", sidebar() ? "text-sidebar-muted-foreground" : "text-muted-foreground")}>
              {subtitle()}
            </Text>
          )}
        </If>
      </View>
      {props.trailing}
    </Base>
  );
}

/** How a row of a tree looks: indented by depth, with a chevron on folders. */
export function TreeRow(props: {
  label: string;
  depth: number;
  folder?: boolean;
  expanded?: boolean;
  icon?: IconName;
  trailing?: JSX.Element;
}) {
  return (
    <View class="min-w-0 flex-1 flex-row items-center gap-1.5" style={{ paddingLeft: props.depth * 14 }}>
      <If when={props.folder} else={<View class="size-3.5" />}>
        <Icon name={props.expanded ? "chevron-down" : "chevron-right"} size="sm" />
      </If>
      <If when={props.icon}>{(icon) => <Icon name={icon()} size="sm" />}</If>
      <Text class="min-w-0 flex-1 text-sm text-foreground truncate">
        {props.label}
      </Text>
      {props.trailing}
    </View>
  );
}

export type { TreeItem };

/** A virtualized tree with arrow keys, expansion and typeahead. */
export function Tree(props: {
  items: readonly TreeItem[];
  expanded: readonly string[];
  selected?: string | null;
  accessibilityLabel: string;
  icon?: (id: string, folder: boolean) => IconName;
  class?: string;
  onExpandedChange: (expanded: string[]) => void;
  onSelectedChange?: (id: string) => void;
  /** Enter or a double press. */
  onOpen?: (id: string) => void;
}) {
  return (
    <BaseTree
      items={props.items as TreeItem[]}
      expanded={props.expanded as string[]}
      selected={props.selected ?? null}
      accessibilityLabel={props.accessibilityLabel}
      class={cx("min-h-0 flex-1", props.class)}
      itemClass={cx("min-h-7 flex-row items-center rounded-md px-2 hover:bg-accent selected:bg-accent focus-visible:ring-2 focus-visible:ring-ring", phone("min-h-12 px-3 active:bg-accent"))}
      renderItem={(entry) => (
        <TreeRow
          label={entry.label}
          depth={entry.depth}
          folder={entry.folder}
          expanded={props.expanded.includes(entry.id)}
          icon={props.icon?.(entry.id, entry.folder) ?? (entry.folder ? "folder" : "file")}
        />
      )}
      onExpandedChange={(event) => props.onExpandedChange(event.expanded)}
      onSelectedChange={(event) => props.onSelectedChange?.(event.selected)}
      onAction={(event) => props.onOpen?.(event.id)}
    />
  );
}
