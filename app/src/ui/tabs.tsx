import { cleanup, effect, reduceMotion, Scroll, signal, Text, untracked, View, type ScrollRef, type ViewRef } from "nsh";
import { Button as Press, Tab, Tabs as Base } from "nsh/base";
import { Button } from "./button";
import { cx, focusRing } from "./cx";
import { onPhone, phone } from "./form";
import { Icon, type IconName } from "./icon";
import { ContextMenu, type MenuEntry } from "./menu";
import { tooltip } from "./tooltip";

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
                ? cx("rounded-md text-muted-foreground hover:text-foreground selected:bg-input/72 selected:text-foreground", onPhone() ? "min-h-10 px-3.5 text-sm" : "min-h-6 px-2.5 text-xs")
                : cx("border-b-2 border-transparent text-sm text-muted-foreground hover:text-foreground selected:border-primary selected:text-foreground", onPhone() ? "min-h-12 px-3.5" : "min-h-8 px-2.5"),
            )}
            onPress={() => props.onChange(tab().value)}
          >
            <If when={tab().icon}>{(icon) => <Icon name={icon()} size="sm" tone={props.value === tab().value ? "foreground" : "muted"} />}</If>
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

const DOUBLE_CLICK = 500;

export interface DocumentTab {
  id: string;
  label: string;
  icon?: IconName;
  /** In italics: the next one takes its place. */
  preview?: boolean;
  /** Something in it is not saved yet. */
  unsaved?: boolean;
}

/** Open things side by side in one area, each closable, as in the right panel. */
export function DocumentTabs(props: {
  tabs: readonly DocumentTab[];
  active: string | null;
  accessibilityLabel: string;
  class?: string;
  onActivate: (id: string) => void;
  onClose: (id: string) => void;
  /** A double click on a tab in italics. */
  onKeep?: (id: string) => void;
  /** Tabs can be dragged to another place in the row. */
  onMove?: (id: string, to: number) => void;
  /** The menu of a tab. */
  menu?: (id: string) => readonly MenuEntry[];
}) {
  let strip: ScrollRef | undefined;
  const offset = signal(0);
  const room = signal({ box: 0, content: 0 });
  const overflows = () => room().content > room().box + 1;
  const scrollBy = (step: number) => {
    const { box, content } = untracked(room);
    const to = Math.min(content - box, Math.max(0, untracked(offset) + step));
    strip?.scrollTo({ x: to, animated: !untracked(reduceMotion) });
  };
  const page = () => Math.max(120, untracked(room).box * 0.75);
  const views = new Map<string, ViewRef>();
  effect(() => {
    const id = props.active;
    if (id === null || props.tabs.length === 0) return;
    requestAnimationFrame(() => views.get(id)?.reveal({ horizontal: "nearest", vertical: "nearest", animated: !untracked(reduceMotion) }));
  });
  return (
    <View class={cx("min-w-0 shrink flex-row items-center gap-1", props.class)}>
      <Scroll
        ref={(view: ScrollRef) => (strip = view)}
        horizontal
        keyboardShouldPersistTaps="handled"
        scrollbar={false}
        class="min-w-0 shrink"
        onLayout={(event) => room.update((now) => ({ ...now, box: event.bounds.size.width }))}
        onScroll={(event) => offset.set(event.offset.x)}
        onWheel={(event) => {
          if (event.delta.x === 0) scrollBy(event.delta.y * (event.deltaMode === "lines" ? 48 : 1));
        }}
      >
        <View class="flex-row" onLayout={(event) => room.update((now) => ({ ...now, content: event.bounds.size.width }))}>
        <Base accessibilityLabel={props.accessibilityLabel} class="flex-row items-center gap-1">
          <Each of={props.tabs} key={(tab) => tab.id}>
            {(tab, index) => {
              const on = () => props.active === tab().id;
              const id = untracked(tab).id;
              cleanup(() => void views.delete(id));
              // A tab does not say how often it was clicked.
              let pressed = -DOUBLE_CLICK;
              const body = (
                <View
                  ref={(view: ViewRef) => void views.set(id, view)}
                  class={cx(
                    "group min-h-7 flex-row items-center rounded-md data-dragging:opacity-50 data-drag-over:bg-primary/15",
                    phone("min-h-11"),
                    on() ? "bg-accent" : "hover:bg-accent",
                  )}
                  tooltip={tooltip(tab().label)}
                  dragValue={props.onMove ? { tab: tab().id } : undefined}
                  canDrop={(value) => typeof value === "object" && value !== null && "tab" in value && value.tab !== tab().id}
                  onDrop={props.onMove ? (event) => props.onMove!((event.value as { tab: string }).tab, index()) : undefined}
                  onAuxClick={(event) => {
                    if (event.button === "middle") props.onClose(tab().id);
                  }}
                >
                  <Tab
                    selected={on()}
                    accessibilityLabel={tab().unsaved ? `${tab().label}, not saved yet` : tab().label}
                    class={cx("min-h-7 flex-row items-center gap-1.5 rounded-md pl-2 pr-1", phone("min-h-11 pl-3"), focusRing)}
                    onPress={() => {
                      const now = performance.now();
                      props.onActivate(tab().id);
                      if (now - pressed < DOUBLE_CLICK) props.onKeep?.(tab().id);
                      pressed = now;
                    }}
                  >
                    <If when={tab().icon}>{(icon) => <Icon name={icon()} size="sm" tone={on() ? "foreground" : "muted"} />}</If>
                    <Text class={cx("max-w-40 truncate text-xs font-medium", tab().preview && "italic", on() ? "text-foreground" : "text-muted-foreground")}>
                      {tab().label}
                    </Text>
                  </Tab>
                  <Press
                    accessibilityLabel={`Close ${tab().label}`}
                    class={cx("mr-0.5 size-5 items-center justify-center rounded-sm hover:bg-accent", phone("size-9"), focusRing)}
                    onPress={() => props.onClose(tab().id)}
                  >
                    <View class={cx("size-1.5 rounded-full bg-foreground group-hover:hidden", !tab().unsaved && "hidden")} />
                    <View class={cx(tab().unsaved && "hidden group-hover:flex")}>
                      <Icon name="x" size="xs" />
                    </View>
                  </Press>
                </View>
              );
              return props.menu ? <ContextMenu trigger={body} items={props.menu(tab().id)} /> : body;
            }}
          </Each>
        </Base>
        </View>
      </Scroll>
      <If when={overflows()}>
        <View class="flex-row" role="group" accessibilityLabel="Scroll panel tabs">
          <Button variant="ghost" size="icon-xs" icon="chevron-left" accessibilityLabel="Scroll tabs left" hint="Scroll tabs left" disabled={offset() <= 0} onPress={() => scrollBy(-page())} />
          <Button
            variant="ghost"
            size="icon-xs"
            icon="chevron-right"
            accessibilityLabel="Scroll tabs right"
            hint="Scroll tabs right"
            disabled={offset() >= room().content - room().box - 1}
            onPress={() => scrollBy(page())}
          />
        </View>
      </If>
    </View>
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
