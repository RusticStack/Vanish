// The buttons of an area, and the list of its terminals once there is more than one.
import { Text, View } from "nsh";
import { shortcutFor } from "../../shell/api";
import { Button, DocumentTabRow, Icon, ScrollArea, type IconName } from "../../ui";
import { activeGroup, canSplit, MAX_PER_GROUP, type Group, type Layout } from "./layout";

export interface Actions {
  add(): void;
  split(stacked: boolean): void;
  close(terminal: string): void;
  activate(terminal: string): void;
  /** Left out in the right panel, which has its own button. */
  hide?: () => void;
}

export function Buttons(props: { layout: Layout; actions: Actions }) {
  const full = () => !canSplit(props.layout);
  const hint = (text: string) => (full() ? `${text} (at most ${MAX_PER_GROUP} in a tab)` : text);
  return (
    <>
      <Button variant="ghost" size="icon-xs" icon="square-split-horizontal" accessibilityLabel="Split right" hint={hint("Split right")} keys={shortcutFor("terminal.split")} disabled={full()} onPress={() => props.actions.split(false)} />
      <Button variant="ghost" size="icon-xs" icon="square-split-vertical" accessibilityLabel="Split down" hint={hint("Split down")} keys={shortcutFor("terminal.splitVertical")} disabled={full()} onPress={() => props.actions.split(true)} />
      <Button variant="ghost" size="icon-xs" icon="plus" accessibilityLabel="New terminal" hint="New terminal" keys={shortcutFor("terminal.new")} onPress={() => props.actions.add()} />
      <Button
        variant="ghost"
        size="icon-xs"
        icon="trash-2"
        accessibilityLabel="Close terminal"
        hint="Close terminal"
        keys={shortcutFor("terminal.close")}
        disabled={props.layout.active === null}
        onPress={() => props.layout.active !== null && props.actions.close(props.layout.active)}
      />
      <If when={props.actions.hide !== undefined}>
        <Button variant="ghost" size="icon-xs" icon="chevron-down" accessibilityLabel="Hide terminals" hint="Hide terminals" keys={shortcutFor("terminal.toggle")} onPress={() => props.actions.hide?.()} />
      </If>
    </>
  );
}

const kind = (group: Group): { label: string; icon: IconName } =>
  group.terminals.length < 2
    ? { label: "Single", icon: "square" }
    : group.stacked
      ? { label: "Stacked", icon: "square-split-vertical" }
      : { label: "Side by side", icon: "square-split-horizontal" };

/** The terminals by tab. Groups are named only when one of them is split. */
export function TerminalList(props: { layout: Layout; label: (terminal: string) => string; actions: Actions }) {
  const splits = () => props.layout.groups.some((group) => group.terminals.length > 1);
  return (
    <View class="w-44 border-l border-border">
      <View class="flex-row items-center justify-end gap-0.5 border-b border-border px-1 py-0.5">
        <Buttons layout={props.layout} actions={props.actions} />
      </View>
      <ScrollArea>
        <View class="gap-1 p-1" role="tablist" accessibilityLabel="Terminals">
          <Each of={props.layout.groups} key={(group) => group.id}>
            {(group) => (
              <View class="gap-0.5">
                <If when={splits()}>
                  <View class="flex-row items-center gap-1 px-1.5 pt-1">
                    <Icon name={kind(group()).icon} size="xs" tone={activeGroup(props.layout)?.id === group().id ? "foreground" : "muted"} />
                    <Text class="text-2xs text-muted-foreground">{kind(group()).label}</Text>
                  </View>
                </If>
                <Each of={group().terminals} key={(terminal) => terminal}>
                  {(terminal) => (
                    <DocumentTabRow
                      label={props.label(terminal())}
                      icon="square-terminal"
                      selected={props.layout.active === terminal()}
                      onPress={() => props.actions.activate(terminal())}
                      onClose={() => props.actions.close(terminal())}
                    />
                  )}
                </Each>
              </View>
            )}
          </Each>
        </View>
      </ScrollArea>
    </View>
  );
}
