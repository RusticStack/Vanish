// The project's scripts: one to run at a press, the others and a new one behind the chevron.
import { signal, Text, untracked, View } from "nsh";
import { ActionDialog, actionIcons } from "../../shell/actions";
import { attempt, panelKey, registerCommands } from "../../shell/api";
import { openInBrowser } from "../../shell/browser";
import { runInTerminal } from "../../shell/terminals";
import { cx, focusRing, Icon, phone } from "../../ui";
import { followPanel, type Beside, type PanelScript, type ThreadPanelState } from "./data";
import { SplitRow } from "./split-row";
import { lastRun, setLastRun } from "./state";

const run = (beside: Beside, script: PanelScript) => {
  setLastRun(beside.server, beside.projectId, script.id);
  const here = untracked(panelKey);
  const started = runInTerminal(beside.chat, script.command, { stopOnSettle: script.stopOnSettle }).then(() => {
    // Not over another chat that the user went to meanwhile.
    if (script.preview && untracked(panelKey) === here) openInBrowser(script.preview);
  });
  void attempt(`Could not run ${script.name}`, started);
};

/** The project's scripts as commands: in the palette, and for shortcuts to `script.<id>.run`. */
export function ScriptCommands(props: Beside) {
  const panel = followPanel(props);
  return (
    <Each of={panel()?.scripts ?? []} key={(script) => script.id}>
      {(script) => {
        registerCommands([
          {
            id: `script.${untracked(script).id}.run`,
            get title() {
              return `Run ${script().name}`;
            },
            icon: "play",
            keywords: ["script", "terminal"],
            run: () => run(props, untracked(script)),
          },
        ]);
        return null;
      }}
    </Each>
  );
}

export function Scripts(props: Beside & { panel: ThreadPanelState }) {
  // The script in the dialog, null for a new one.
  const editing = signal<{ id: string | null } | null>(null);
  const of = (id: string | null | undefined) => props.panel.scripts.find((script) => script.id === id);
  const first = () => of(lastRun(props.server, props.projectId)) ?? of(props.panel.primary) ?? props.panel.scripts[0];
  return (
    <>
      <If
        when={first()}
        else={
          <View
            class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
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
            onPress={() => run(props, script())}
            items={[
              ...props.panel.scripts.map((other) => ({
                label: other.onWorktree ? `${other.name} (setup)` : other.name,
                icon: actionIcons[other.icon].name,
                onSelect: () => run(props, other),
              })),
              "separator",
              { label: "Edit", icon: "settings", items: props.panel.scripts.map((other) => ({ label: other.name, onSelect: () => editing.set({ id: other.id }) })) },
              { label: "Add project script", icon: "plus", onSelect: () => editing.set({ id: null }) },
            ]}
          />
        )}
      </If>
      <If when={editing()}>
        {(open) => <ActionDialog server={props.server} project={props.projectId} id={open().id} onClose={() => editing.set(null)} />}
      </If>
    </>
  );
}
