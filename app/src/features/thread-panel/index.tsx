// The card over the chat's top right: where the chat runs, its folder and scripts, what else
// belongs to it, its tasks, and how much of the limits and of its context is used.
import { Scroll, Text, View, type JSX } from "nsh";
import { client } from "../../shell/api";
import { FamilySections } from "../../shell/family";
import { chooseEditor, editorsOf, openInEditor, preferredEditor } from "../../shell/files";
import { GitSection, workspaceChoice, WorkspacePicker } from "../../shell/git";
import { ContextMenu, cx, EditorIcon, Icon, onePage, onPhone, type MenuEntry } from "../../ui";
import { Automations } from "./automations";
import { Blocks } from "./blocks";
import { followPanel, type Beside, type ThreadPanelState } from "./data";
import { MachineLoadRows } from "./machine-load";
import { PullRequests } from "./pull-requests";
import { Scripts } from "./scripts";
import { Servers } from "./servers";
import { SplitRow } from "./split-row";
import { isDefault, parts, resetPanel, shows, togglePart, type BlockId } from "./state";
import { Tasks } from "./tasks";
import { ContextRow, SpentRows, UsageRows } from "./usage";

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

/** Beside a chat, or beside a new one of the project. `floating` leaves the frame to the popup around it. */
export function ThreadPanel(props: Beside & { floating?: boolean }) {
  const state = followPanel(props);
  const choices = (): MenuEntry[] => [
    ...parts.map((part) => ({ label: part.label, checked: shows(part.id), onSelect: () => togglePart(part.id) })),
    "separator",
    { label: "Reset to default", disabled: isDefault(), onSelect: resetPanel },
  ];
  /** The project, when the chat has one and its Git part is wanted. */
  const git = () => (shows("git") ? props.projectId : null);
  /** A new chat works in the worktree chosen for it, as soon as one is. */
  const folder = (panel: ThreadPanelState) => (props.chat ? null : workspaceChoice(props.server, props.projectId).worktreePath) ?? panel.folder;
  const nothing = () => parts.every((part) => !shows(part.id));
  const content = (panel: () => ThreadPanelState): Record<BlockId, () => JSX.Element> => ({
    server: () => <If when={shows("server")}><Server server={props.server} thisMachine={panel().thisMachine} /></If>,
    workspace: () => <If when={git()}>{(project) => <WorkspacePicker chat={props.chat} server={props.server} projectId={project()} layout="panel" />}</If>,
    editor: () => <If when={shows("editor") && !onPhone() ? folder(panel()) : null}>{(path) => <OpenIn server={props.server} folder={path()} reachable={panel().reachable} />}</If>,
    scripts: () => <If when={shows("scripts") && panel().folder}><Scripts chat={props.chat} server={props.server} projectId={props.projectId} panel={panel()} /></If>,
    git: () => {
      const pulls = () => <If when={shows("git") && panel().pullRequests.length > 0 ? props.chat : null}>{(chat) => <PullRequests chat={chat()} pullRequests={panel().pullRequests} />}</If>;
      return <If when={git()} else={pulls()}>{(project) => <GitSection chat={props.chat} server={props.server} projectId={project()} underBranch={pulls()} />}</If>;
    },
    servers: () => <If when={shows("servers") ? props.chat : null}>{(chat) => <Servers chat={chat()} thisMachine={panel().thisMachine} />}</If>,
    automations: () => <If when={shows("automations") ? props.chat : null}>{(chat) => <Automations chat={chat()} />}</If>,
    family: () => <If when={props.chat}>{(chat) => <FamilySections chat={chat()} lineage={shows("lineage")} sideChats={shows("sideChats")} />}</If>,
    tasks: () => <If when={shows("tasks") && panel().tasks.length > 0}><Tasks tasks={panel().tasks} /></If>,
    usage: () => <If when={shows("usage") ? panel().limits : null}>{(limits) => <UsageRows limits={limits()} />}</If>,
    spent: () => <If when={shows("spent") ? props.chat : null}>{(chat) => <SpentRows chat={chat()} />}</If>,
    context: () => <If when={shows("context") ? panel().context : null}>{(context) => <ContextRow context={context()} />}</If>,
    machineLoad: () => <If when={shows("machineLoad") ? props.server : null}>{(server) => <MachineLoadRows server={server()} />}</If>,
  });
  return (
    <If when={state()}>
      {(panel) => (
        <ContextMenu
          items={choices()}
          trigger={
            <View class={cx(onePage() ? "max-h-full w-full" : "w-70", !onePage() && (props.floating ? "min-h-0 shrink" : "max-h-full rounded-2xl border border-border bg-card"))} accessibilityLabel="Thread details" role="group">
              <Scroll class="min-h-0 shrink" contentClass="p-2">
                <Blocks render={content(panel)} />
                <If when={nothing()}><Text class="px-2 py-1 text-xs text-muted-foreground">{onPhone() ? "Touch and hold to choose what to show" : "Right-click to choose what to show"}</Text></If>
              </Scroll>
            </View>
          }
        />
      )}
    </If>
  );
}
