// The project's scripts: one to run at a press, the others and a new one behind the chevron.
import { signal, Text, View } from "nsh";
import { ActionDialog, actionIcons } from "../../shell/actions";
import { attempt, type ChatRef } from "../../shell/api";
import { runInTerminal } from "../../shell/terminals";
import { cx, focusRing, Icon } from "../../ui";
import type { PanelScript, ThreadPanelState } from "./data";
import { SplitRow } from "./split-row";
import { lastRun, setLastRun } from "./state";

export function Scripts(props: { chat: ChatRef | null; server: string; project: string | null; panel: ThreadPanelState }) {
  // The script in the dialog, null for a new one.
  const editing = signal<{ id: string | null } | null>(null);
  const of = (id: string | null | undefined) => props.panel.scripts.find((script) => script.id === id);
  const first = () => of(lastRun(props.server, props.project)) ?? of(props.panel.primary) ?? props.panel.scripts[0];
  const run = (script: PanelScript) => {
    setLastRun(props.server, props.project, script.id);
    void attempt(`Could not run ${script.name}`, runInTerminal(props.chat, script.command));
  };
  return (
    <>
      <If
        when={first()}
        else={
          <View
            class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", focusRing)}
            role="button"
            focusable
            accessible
            accessibilityLabel="Add project script"
            onPress={() => editing.set({ id: null })}
          >
            <Icon name="plus" size="sm" />
            <Text class="text-sm font-medium text-foreground">Add project script</Text>
          </View>
        }
      >
        {(script) => (
          <SplitRow
            icon={actionIcons[script().icon].name}
            label={script().name}
            accessibilityLabel={`Run ${script().name}`}
            choose="Script actions"
            onPress={() => run(script())}
            items={[
              ...props.panel.scripts.map((other) => ({
                label: other.onWorktree ? `${other.name} (setup)` : other.name,
                icon: actionIcons[other.icon].name,
                onSelect: () => run(other),
              })),
              "separator",
              { label: "Edit", icon: "settings", items: props.panel.scripts.map((other) => ({ label: other.name, onSelect: () => editing.set({ id: other.id }) })) },
              { label: "Add project script", icon: "plus", onSelect: () => editing.set({ id: null }) },
            ]}
          />
        )}
      </If>
      <If when={editing()}>
        {(open) => <ActionDialog server={props.server} project={props.project} id={open().id} onClose={() => editing.set(null)} />}
      </If>
    </>
  );
}
