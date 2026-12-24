// The card over the chat's top right: where the chat runs, its folder and scripts, and how
// much of the limits and of its context is used.
import { Text, View } from "nsh";
import type { ChatRef } from "../../shell/api";
import { GitSection } from "../../shell/git";
import { ContextMenu, Icon, toast } from "../../ui";
import { panelData, type Panel } from "./data";
import { Scripts } from "./scripts";
import { SplitRow } from "./split-row";
import { lastEditor, parts, setLastEditor, shows, togglePart } from "./state";
import { ContextRow, UsageRows } from "./usage";

function Server(props: { panel: Panel }) {
  return (
    <View class="min-h-8 flex-row items-center gap-2 px-2">
      <Icon name={props.panel.thisMachine ? "laptop" : "server"} size="sm" />
      <Text class="min-w-0 flex-1 truncate text-sm text-muted-foreground">{props.panel.server}</Text>
      {props.panel.trouble ? (
        <View class="shrink-0 flex-row items-center gap-1">
          <Icon name="unplug" size="xs" />
          <Text class="text-xs text-muted-foreground">{props.panel.trouble}</Text>
        </View>
      ) : null}
    </View>
  );
}

function OpenIn(props: { chat: ChatRef; panel: Panel }) {
  const editor = () => props.panel.editors.find((item) => item.id === lastEditor()) ?? props.panel.editors[0];
  const open = async (id: string, label: string) => {
    setLastEditor(id);
    try {
      await panelData().openIn(props.chat, id);
    } catch (error) {
      toast({ type: "error", title: `Could not open ${label}`, description: error instanceof Error ? error.message : String(error) });
    }
  };
  return (
    <SplitRow
      icon="square-arrow-out-up-right"
      label={editor() ? `Open in ${editor()!.label}` : "Open in editor"}
      disabled={!editor() || props.panel.noEditors !== null}
      choose="Choose editor"
      onPress={() => editor() && void open(editor()!.id, editor()!.label)}
      items={
        props.panel.noEditors !== null || props.panel.editors.length === 0
          ? [{ label: props.panel.noEditors ?? "No installed editors found", disabled: true }]
          : props.panel.editors.map((item) => ({ label: item.label, checked: item.id === editor()?.id, onSelect: () => void open(item.id, item.label) }))
      }
    />
  );
}

export { ScriptCommands } from "./scripts";

export function ThreadPanel(props: { chat: ChatRef }) {
  const choices = () => parts.map((part) => ({ label: part.label, checked: shows(part.id), onSelect: () => togglePart(part.id) }));
  const nothing = () => parts.every((part) => !shows(part.id));
  const rule = (panel: Panel) => (shows("usage") && panel.usage !== null) || (shows("context") && panel.context !== null);
  return (
    <If when={panelData().panel(props.chat)}>
      {(panel) => (
        <ContextMenu
          items={choices()}
          trigger={
            <View class="w-70 gap-0.5 rounded-2xl border border-border bg-card p-2" accessibilityLabel="Thread details" role="group">
              {shows("server") ? <Server panel={panel()} /> : null}
              {shows("editor") && panel().folder !== null ? <OpenIn chat={props.chat} panel={panel()} /> : null}
              {shows("scripts") && panel().folder !== null ? <Scripts chat={props.chat} scripts={panel().scripts} /> : null}
              {shows("git") && panel().folder !== null ? (
                <>
                  <View class="-mx-2 my-1 h-px bg-border" />
                  <GitSection chat={props.chat} />
                </>
              ) : null}
              {rule(panel()) ? <View class="-mx-2 my-1 h-px bg-border" /> : null}
              {shows("usage") && panel().usage ? <UsageRows usage={panel().usage!} /> : null}
              {shows("context") && panel().context ? <ContextRow context={panel().context!} /> : null}
              {nothing() ? <Text class="px-2 py-1 text-xs text-muted-foreground">Right-click to choose what to show</Text> : null}
            </View>
          }
        />
      )}
    </If>
  );
}
