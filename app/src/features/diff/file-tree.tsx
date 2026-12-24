// The changed files as a tree beside the lines.
import { computed, signal, Text, untracked, View } from "nsh";
import { Tree } from "nsh/base";
import type { DiffHeader, PathItem } from "vanish-native";
import { Button, cx, Icon, onPhone } from "../../ui";
import { diffColors, DiffStat } from "../../shell/api";
import type { Shown } from "./comparison";

const marks: Record<DiffHeader["status"], { letter: string; label: string }> = {
  added: { letter: "A", label: "added" },
  deleted: { letter: "D", label: "deleted" },
  modified: { letter: "M", label: "modified" },
  renamed: { letter: "R", label: "renamed" },
};

function foldersOf(items: readonly PathItem[], into: string[] = []): string[] {
  for (const item of items) {
    if (!item.children) continue;
    into.push(item.id);
    foldersOf(item.children, into);
  }
  return into;
}

export function FileTree(props: { shown: Shown; onOpen: (path: string) => void }) {
  const listing = computed(() => props.shown.state().listing);
  const hidden = computed(() => props.shown.state().files);
  const items = computed(() => (listing(), hidden(), props.shown.rust.tree()));
  const folders = computed(() => foldersOf(items()));
  // Folders start open; only those the user closed are kept.
  const closed = signal<ReadonlySet<string>>(new Set());
  const expanded = computed(() => folders().filter((folder) => !closed().has(folder)));
  const selected = signal<string | null>(null);
  const color = (status: DiffHeader["status"]) => (status === "added" ? diffColors().added : status === "deleted" ? diffColors().deleted : "text-info-foreground");
  const header = (path: string) => {
    const index = props.shown.rust.indexOf(path);
    return index === null ? null : props.shown.rust.header(index);
  };
  return (
    <View class="min-h-0 flex-1" role="region" accessibilityLabel="Changed files">
      <View class={cx("flex-row items-center gap-2", onPhone() ? "h-12 pl-4 pr-2" : "h-7 px-2")}>
        <Text class={cx("font-medium text-foreground", onPhone() ? "text-sm" : "text-xs")}>Files</Text>
        <Text class={cx("flex-1 text-muted-foreground", onPhone() ? "text-sm" : "text-xs")}>{props.shown.state().files}</Text>
        <If when={folders().length > 0}>
          <Button
            variant="ghost"
            size="icon-xs"
            icon={expanded().length > 0 ? "chevrons-down-up" : "chevrons-up-down"}
            accessibilityLabel={expanded().length > 0 ? "Collapse all folders" : "Expand all folders"}
            hint={expanded().length > 0 ? "Collapse all folders" : "Expand all folders"}
            onPress={() => closed.set(untracked(expanded).length > 0 ? new Set(folders()) : new Set())}
          />
        </If>
      </View>
      <Tree
        class="min-h-0 flex-1"
        listClass="px-1 pb-2"
        accessibilityLabel="Changed files"
        items={items() as never}
        expanded={expanded()}
        selected={selected()}
        itemClass={cx("group w-full flex-row items-center rounded-md px-1.5 hover:bg-accent selected:bg-accent focus-visible:ring-2 focus-visible:ring-ring", onPhone() ? "min-h-12" : "min-h-6")}
        renderItem={(entry) => {
          const file = entry.folder ? null : header(entry.id);
          const status = entry.folder ? null : (file?.status ?? "modified");
          return (
            <View class={cx("min-w-0 flex-1 flex-row items-center", onPhone() ? "gap-3" : "gap-1.5")} style={{ paddingLeft: entry.depth * (onPhone() ? 20 : 12) }}>
              <If when={entry.folder} else={<View class="size-3" />}>
                <Icon name="chevron-right" size="xs" class="group-aria-expanded:rotate-90" />
                <Icon name="folder" size={onPhone() ? "md" : "sm"} />
              </If>
              <Text class={cx("min-w-0 flex-1 truncate", onPhone() ? "text-base" : "text-xs", status === "deleted" ? "text-muted-foreground line-through" : "text-foreground")}>{entry.label}</Text>
              {onPhone() && file ? <DiffStat added={file.added} deleted={file.deleted} size="xs" /> : null}
              <If when={status}>
                {(now) => (
                  <Text class={cx("font-mono text-2xs", color(now()))} accessibilityLabel={marks[now()].label}>
                    {marks[now()].letter}
                  </Text>
                )}
              </If>
            </View>
          );
        }}
        onExpandedChange={(event) => {
          const open = new Set(event.expanded);
          closed.set(new Set(folders().filter((folder) => !open.has(folder))));
        }}
        onSelectedChange={(event) => selected.set(event.selected)}
        onItemPress={(event) => {
          if (!event.id.endsWith("/")) props.onOpen(event.id);
        }}
        onAction={(event) => {
          if (!event.id.endsWith("/")) props.onOpen(event.id);
        }}
      />
    </View>
  );
}
