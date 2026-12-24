// The card over the chat's top right: where the chat runs, its folder and scripts, what else
// belongs to it, and how much of the limits and of its context is used.
import { Scroll, Text, View } from "nsh";
import { client } from "../../shell/api";
import { FamilySections } from "../../shell/family";
import { chooseEditor, editorsOf, openInEditor, preferredEditor } from "../../shell/files";
import { GitSection, workspaceChoice, WorkspacePicker } from "../../shell/git";
import { ContextMenu, cx, EditorIcon, Icon, onePage, onPhone } from "../../ui";
import { Automations } from "./automations";
import { followPanel, type Beside, type ThreadPanelState } from "./data";
import { MachineLoadRows } from "./machine-load";
import { Scripts } from "./scripts";
import { Servers } from "./servers";
import { SplitRow } from "./split-row";
import { parts, shows, togglePart } from "./state";
import { ContextRow, UsageRows } from "./usage";

const connectionOf = (server: string) => client().connections().find((connection) => connection.server === server);

function Server(props: { server: string; thisMachine: boolean }) {
  const trouble = () => (connectionOf(props.server)?.connected ? null : connectionOf(props.server)?.text);
  return (
    <View class={cx("flex-row items-center gap-2 px-2", onPhone() ? "min-h-12" : "min-h-8")}>
      <Icon name={props.thisMachine ? "laptop" : "server"} size="sm" />
      <Text class="min-w-0 flex-1 truncate text-sm text-muted-foreground">{connectionOf(props.server)?.label ?? ""}</Text>
      <If when={trouble()}>
        {(text) => (
          <View class="shrink-0 flex-row items-center gap-1">
            <Icon name="unplug" size="xs" />
            <Text class="text-xs text-muted-foreground">{text()}</Text>
          </View>
        )}
      </If>
    </View>
  );
}

function OpenIn(props: { server: string; folder: string; reachable: boolean }) {
  const editors = () => (props.reachable ? editorsOf(props.server) : []);
  const editor = () => (props.reachable ? preferredEditor(props.server) : null);
  const none = () => (props.reachable ? "No installed editors found" : `No SSH route to ${connectionOf(props.server)?.label ?? "this computer"}`);
  return (
    <SplitRow
      mark={<EditorIcon editor={editor()?.id} />}
      label={editor() ? `Open in ${editor()!.name}` : "Open in editor"}
      disabled={editor() === null}
      choose="Choose editor"
      onPress={() => editor() && void openInEditor(props.server, props.folder, editor()!)}
      items={
        editors().length === 0
          ? [{ label: none(), disabled: true }]
          : editors().map((item) => ({ label: item.name, mark: () => <EditorIcon editor={item.id} />, checked: item.id === editor()?.id, onSelect: () => chooseEditor(item.id) }))
      }
    />
  );
}

export { ScriptCommands } from "./scripts";

const Rule = () => <View class="-mx-2 my-1 h-px bg-border" />;

/** Beside a chat, or beside a new one of the project. `floating` leaves the frame to the popup around it. */
export function ThreadPanel(props: Beside & { floating?: boolean }) {
  const state = followPanel(props);
  const choices = () => parts.map((part) => ({ label: part.label, checked: shows(part.id), onSelect: () => togglePart(part.id) }));
  /** The project, when the chat has one and its Git part is wanted. */
  const git = () => (shows("git") ? props.projectId : null);
  /** A new chat works in the worktree chosen for it, as soon as one is. */
  const folder = (panel: ThreadPanelState) => (props.chat ? null : workspaceChoice(props.server, props.projectId).worktreePath) ?? panel.folder;
  const nothing = () => parts.every((part) => !shows(part.id));
  const rule = (panel: ThreadPanelState) => (shows("usage") && panel.limits != null) || (shows("context") && panel.context != null) || shows("machineLoad");
  return (
    <If when={state()}>
      {(panel) => (
        <ContextMenu
          items={choices()}
          trigger={
            <View class={cx(onePage() ? "max-h-full w-full" : "w-70", !onePage() && (props.floating ? "min-h-0 shrink" : "max-h-full rounded-2xl border border-border bg-card"))} accessibilityLabel="Thread details" role="group">
              <Scroll class="min-h-0 shrink" contentClass="gap-0.5 p-2">
                <If when={shows("server")}><Server server={props.server} thisMachine={panel().thisMachine} /></If>
                <If when={git()}>{(project) => <WorkspacePicker chat={props.chat} server={props.server} projectId={project()} layout="panel" />}</If>
                <If when={shows("editor") && !onPhone() ? folder(panel()) : null}>{(path) => <OpenIn server={props.server} folder={path()} reachable={panel().reachable} />}</If>
                <If when={shows("scripts") && panel().folder}><Scripts chat={props.chat} server={props.server} projectId={props.projectId} panel={panel()} /></If>
                <If when={git()}><Rule /></If>
                <If when={git()}>
                  {(project) => <GitSection chat={props.chat} server={props.server} projectId={project()} />}
                </If>
                <If when={props.chat}>
                  {(chat) => (
                    <>
                      <If when={shows("servers")}><Servers chat={chat()} thisMachine={panel().thisMachine} /></If>
                      <If when={shows("automations")}><Automations chat={chat()} /></If>
                      <FamilySections chat={chat()} lineage={shows("lineage")} sideChats={shows("sideChats")} />
                    </>
                  )}
                </If>
                <If when={rule(panel())}><Rule /></If>
                <If when={shows("usage") ? panel().limits : null}>{(limits) => <UsageRows limits={limits()} />}</If>
                <If when={shows("context") ? panel().context : null}>{(context) => <ContextRow context={context()} />}</If>
                <If when={shows("machineLoad") ? props.server : null}>{(server) => <MachineLoadRows server={server()} />}</If>
                <If when={nothing()}><Text class="px-2 py-1 text-xs text-muted-foreground">{onPhone() ? "Touch and hold to choose what to show" : "Right-click to choose what to show"}</Text></If>
              </Scroll>
            </View>
          }
        />
      )}
    </If>
  );
}
