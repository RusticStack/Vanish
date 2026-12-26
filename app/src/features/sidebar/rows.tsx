// The lines between threads: drafts, group and project headings, shelves, "show more".
import { computed, signal, Text, View, type JSX } from "nsh";
import { setting } from "../../shell/api";
import { Button, ContextMenu, cx, focusRing, Icon, markBackground, phone, ProjectIcon } from "../../ui";
import { discardDraft, openDraft } from "./actions";
import { sidebarData, type DraftRow, type FolderRow, type GroupRow, type MoreRow, type Row, type ShelfRow } from "./data";
import { DropLine, folderDrag, rowDrag, takes } from "./drag";
import { filesOver, rowTakesFiles } from "./file-drop";
import { findEntry, folderEntries, groupEntries, projectEntries, threadIn } from "./menus";
import { placed } from "./places";
import { ProjectBadge } from "./project-badge";
import { showMoreSettled, toggleGroup, toggleProjectFolder, toggleProjectRest, toggleShelf } from "./state";
import { StatusMark, statusWords } from "./status";
import { ThreadLine } from "./thread-row";

const press = "rounded-md hover:bg-sidebar-hover";
const tint = (icon: GroupRow["icon"]) => (setting("sidebarThreadGroupTint") ? markBackground(icon) : undefined);

function Group(props: { id: string; row: GroupRow }) {
  return (
    <ContextMenu
      items={groupEntries(props.id, props.row)}
      trigger={
        <View
          class={cx("min-h-9 flex-row items-center gap-1.5 px-2.5", phone("min-h-12 px-4"), press, focusRing, tint(props.row.icon), props.row.collapsed && props.row.active && "bg-sidebar-active")}
          role="button"
          focusable
          accessible
          accessibilityLabel={props.row.name}
          accessibilityValue={{ text: [`${props.row.members.length} threads`, statusWords(props.row.status)].filter(Boolean).join(", ") }}
          accessibilityState={{ expanded: !props.row.collapsed }}
          onPress={() => toggleGroup(props.row.collapseKey)}
          {...rowDrag(() => props.id)}
          {...placed(() => props.id)}
        >
          <Icon name={props.row.collapsed ? "chevron-right" : "chevron-down"} size="xs" tone="sidebar-muted" />
          <If when={props.row.icon} else={<Icon name="folder" size="sm" tone="sidebar-muted" />}>
            {(mark) => <ProjectIcon name={props.row.name} mark={mark()} size="xs" />}
          </If>
          <Text class="min-w-0 flex-1 truncate text-sm font-medium text-sidebar-foreground">{props.row.name}</Text>
          <If when={props.row.wakesAt != null}><Icon name="alarm-clock" size="xs" tone="sidebar-muted" /></If>
          <If when={props.row.collapsed}><StatusMark status={props.row.status} iconOnly /></If>
          <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{`${props.row.members.length}${props.row.partial ? "+" : ""}`}</Text>
          <DropLine id={props.id} />
        </View>
      }
    />
  );
}

const dots = { attention: "bg-warning", failed: "bg-destructive", working: "bg-info", unread: "bg-success" };
const dotWords = { attention: "Needs you", failed: "Failed", working: "Working", unread: "Done" };

function Folder(props: { id: string; row: FolderRow }) {
  const project = () => findEntry(props.row.project);
  return (
    <ContextMenu
      items={folderEntries(props.row)}
      trigger={
        <View
          class={cx("group min-h-8 flex-row items-center gap-2.5 px-2.5", phone("min-h-12 px-4"), press, focusRing, takes(props.id) && "bg-sidebar-active")}
          role="button"
          focusable
          accessible
          accessibilityLabel={props.row.title}
          accessibilityValue={{ text: props.row.dot ? dotWords[props.row.dot] : "" }}
          accessibilityState={{ expanded: !props.row.collapsed }}
          onPress={() => toggleProjectFolder(props.row.project)}
          {...folderDrag(() => props.id)}
          {...placed(() => props.id)}
        >
          <ProjectBadge project={props.row.project} title={props.row.title} />
          <Text class="min-w-0 flex-1 truncate text-sm font-medium text-sidebar-foreground">{props.row.title}</Text>
          <If when={props.row.pinned}><Icon name="pin" size="xs" tone="sidebar-muted" /></If>
          <If when={props.row.dot}>{(dot) => <View class={cx("size-1.5 rounded-full", dots[dot()])} />}</If>
          <If when={props.row.collapsed && props.row.hidden > 0}><Text class="text-xs tabular-nums text-sidebar-muted-foreground group-hover:hidden">{`${props.row.hidden}`}</Text></If>
          <View class="hidden group-hover:flex">
            <Button size="icon-micro" variant="ghost-muted" icon="plus" hint={`New thread in ${props.row.title}`} onPress={() => project() && threadIn(project()!)} />
          </View>
          <Icon name={props.row.collapsed ? "chevron-right" : "chevron-down"} size="xs" tone="sidebar-muted" />
          <DropLine id={props.id} />
        </View>
      }
    />
  );
}

const shelfNames = { working: "Working", snoozed: "Snoozed", settled: "Settled" };

/** Free height of a short list: the first shelf takes it, so the shelves sit at the bottom. */
export const shelfPush = signal(0);

function Shelf(props: { id: string; row: ShelfRow }) {
  return (
    <View style={{ paddingTop: props.row.first ? shelfPush() : 0 }}>
      <View
        class={cx("min-h-8 flex-row items-center gap-2 px-2.5", phone("min-h-12 px-4"), press, focusRing)}
        role="button"
        focusable
        accessible
        accessibilityLabel={shelfNames[props.row.section]}
        accessibilityValue={{ text: `${props.row.count} threads` }}
        accessibilityState={{ expanded: props.row.open }}
        onPress={() => toggleShelf(props.row.section)}
        {...placed(() => props.id)}
      >
        <Text class="min-w-0 flex-1 truncate text-xs font-medium text-sidebar-muted-foreground">{shelfNames[props.row.section]}</Text>
        <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{`${props.row.count}`}</Text>
        <Icon name={props.row.open ? "chevron-down" : "chevron-right"} size="xs" tone="sidebar-muted" />
      </View>
    </View>
  );
}

function More(props: { id: string; row: MoreRow }) {
  return (
    <Button
      variant="ghost-muted"
      size="compact"
      class={cx("self-start", props.row.project ? "ml-7" : "ml-1")}
      label={props.row.less ? "Show less" : `Show ${props.row.count} more`}
      onPress={() => (props.row.project ? toggleProjectRest(props.row.project) : showMoreSettled())}
      {...placed(() => props.id)}
    />
  );
}

function Draft(props: { id: string; row: DraftRow }) {
  const title = () => findEntry(props.row.project)?.title;
  const discard = () => void discardDraft(props.row.draft);
  const open = () => openDraft(props.row.draft);
  return (
    <ContextMenu
      items={[...projectEntries(props.row), { label: "Discard draft", icon: "trash-2", destructive: true, onSelect: discard }]}
      trigger={
        <View
          class={cx("group my-0.5 min-h-15 justify-center gap-0.5 rounded-md px-2.5 py-2", phone("px-4 py-2.5"), filesOver(props.id) ? "bg-sidebar-selected" : props.row.open ? "bg-sidebar-active" : "bg-warning/4 hover:bg-sidebar-hover", focusRing)}
          role="button"
          focusable
          accessible
          accessibilityLabel={`Draft: ${props.row.preview}`}
          accessibilityState={{ current: props.row.open ? "page" : undefined }}
          onPress={open}
          {...rowTakesFiles(() => props.id, () => ({ draft: props.row.draft, open }))}
          {...placed(() => props.id)}
        >
          <View class="min-h-5 flex-row items-center gap-1.5">
            <Icon name="pencil" size="xs" tone="warning" />
            <If when={title()}>{(name) => <ProjectBadge project={props.row.project} title={name()} />}</If>
            <Text class="min-w-0 flex-1 truncate text-xs text-sidebar-muted-foreground">{title() ?? "No project"}</Text>
            <View class="hidden group-hover:flex">
              <Button size="icon-micro" variant="ghost-muted" icon="x" hint="Discard draft" onPress={discard} />
            </View>
          </View>
          <Text class={cx("truncate text-sm font-medium text-sidebar-foreground", phone("text-base"))}>{props.row.preview}</Text>
        </View>
      }
    />
  );
}

function rowField<K extends "thread" | "group" | "folder" | "shelf" | "more" | "draft">(row: () => Row, key: K) {
  let last: NonNullable<Row[K]>;
  return computed(() => {
    const value = row()[key];
    if (value != null) last = value;
    return last;
  });
}

/** One line of the list, whatever it is. */
export function RowView(props: { id: string }) {
  const row = computed(() => sidebarData().row(props.id));
  const shape = computed<Row["kind"] | null>(() => {
    const now = row();
    if (now.kind === "divider") return "divider";
    return now[now.kind] != null ? now.kind : null;
  });
  const body = (): JSX.Element => {
    const kind = shape();
    switch (kind) {
      case "thread": {
        const thread = rowField(row, "thread");
        return <ThreadLine id={props.id} row={thread()} jump={row().jump ?? null} />;
      }
      case "group": {
        const group = rowField(row, "group");
        return <Group id={props.id} row={group()} />;
      }
      case "folder": {
        const folder = rowField(row, "folder");
        return <Folder id={props.id} row={folder()} />;
      }
      case "shelf": {
        const shelf = rowField(row, "shelf");
        return <Shelf id={props.id} row={shelf()} />;
      }
      case "more": {
        const more = rowField(row, "more");
        return <More id={props.id} row={more()} />;
      }
      case "draft": {
        const draft = rowField(row, "draft");
        return <Draft id={props.id} row={draft()} />;
      }
      case "divider":
        return <View class={cx("mx-2.5 my-2 h-px bg-sidebar-border", phone("mx-4"))} />;
      default:
        return null;
    }
  };
  return <>{body()}</>;
}
