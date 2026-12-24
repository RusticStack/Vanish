// A chat not yet started: the question over the composer with the project it goes to, and
// the screen before there is any project. The server is chosen in the composer.
import { signal, Text, untracked, View } from "nsh";
import { draftKey, findProject, moveContexts, moveDraft, replace, runCommand, shortcutFor } from "../../shell/api";
import { draftGroup, setDraftGroup } from "../../shell/draft-group";
import { Button, cx, EmptyState, focusRing, Icon, Popover, ProjectIcon } from "../../ui";
import { addProject, addProjectAfter } from "./add-project";
import { entryOf, sidebarData, type ProjectEntry } from "./data";
import { ProjectList, type ProjectChoice } from "./project-list";

interface Target {
  server: string;
  projectId: string | null;
}

const keyOf = (to: Target) => draftKey({ chat: null, ...to });
/** The name in the list, else the server's: the list may still be on its way. */
const titleOf = (at: Target) => entryOf(at.server, at.projectId)?.title ?? findProject(at.server, at.projectId)?.title ?? "Choose a project";

/** Moves what is being written to another project; its text goes along. */
function moveTo(from: Target, to: Target) {
  moveContexts(keyOf(from), keyOf(to));
  moveDraft(keyOf(from), keyOf(to));
  setDraftGroup(keyOf(to), untracked(() => draftGroup(keyOf(from))));
  setDraftGroup(keyOf(from), null);
  replace({ name: "draft", server: to.server, projectId: to.projectId });
}

function ProjectPicker(props: Target & { small?: boolean }) {
  const open = signal(false);
  const title = () => (props.projectId === null ? "No project" : titleOf(props));
  const current = () => entryOf(props.server, props.projectId)?.key;
  const adding = addProjectAfter();
  const pick = (project: ProjectEntry) => {
    const member = project.members.find((item) => item.server === props.server) ?? project.members[0];
    open.set(false);
    // The folder's own project stays when an older one of it is chosen again.
    if (member && project.key !== current()) moveTo({ server: props.server, projectId: props.projectId }, { server: member.server, projectId: member.id });
  };
  const choices = (found: ProjectEntry[], searching: boolean): ProjectChoice[] => [
    // The project the chat goes to now comes first.
    ...found
      .sort((a, b) => Number(b.key === current()) - Number(a.key === current()))
      .map((project) => ({ key: project.key, label: project.title, project, chosen: project.key === current(), pick: () => pick(project) })),
    ...(searching ? [] : [{ key: "add", icon: "folder-plus" as const, label: "Add project", pick: () => { adding.ask(); open.set(false); } }]),
  ];
  return (
    <Popover
      open={open()}
      onOpenChange={open.set}
      padding="none"
      align="center"
      class="w-72 p-1"
      onClosed={adding.onClosed}
      trigger={
        <View
          class={cx("min-w-0 shrink flex-row items-center rounded-lg hover:bg-accent", focusRing)}
          role="button"
          focusable
          accessible
          accessibilityLabel={`Project: ${title()}`}
          accessibilityState={{ hasPopup: true, expanded: open() }}
        >
          <Text class={cx("max-w-96 truncate", props.small ? "px-1.5 text-sm text-muted-foreground" : "text-3xl font-medium tracking-tight text-foreground")}>{title()}</Text>
        </View>
      }
    >
      <ProjectList choices={choices} />
    </Popover>
  );
}

/** "What should we build in …?" over the composer of a new chat. */
export function NewThreadHero(props: Target) {
  return (
    <View class="items-center px-6 pb-6">
      <If
        when={props.projectId !== null}
        else={
          <View class="items-center gap-2">
            <Text class="text-3xl tracking-tight text-foreground" role="header">What should we work on?</Text>
            <ProjectPicker small server={props.server} projectId={null} />
          </View>
        }
      >
        <>
          <View class="flex-row flex-wrap items-center justify-center" accessibilityLabel={`What should we build in ${titleOf(props)}?`} role="header">
            <Text class="mr-2 text-3xl tracking-tight text-foreground">What should we build in</Text>
            <ProjectPicker server={props.server} projectId={props.projectId} />
            <Text class="text-3xl tracking-tight text-foreground">?</Text>
          </View>
          <View class="mt-2 items-center">
            <Button
              size="sm"
              variant="ghost-muted"
              label="or start without a project"
              hint="New thread without a project"
              keys={shortcutFor("chat.newWithoutProject")}
              onPress={() => moveTo({ server: props.server, projectId: props.projectId }, { server: props.server, projectId: null })}
            />
          </View>
        </>
      </If>
      <If when={draftGroup(keyOf(props))}>
        {(group) => (
          <View class="mt-3 flex-row items-center gap-1.5 rounded-full border border-border py-0.5 pl-2.5 pr-1">
            <If when={group().icon} else={<Icon name="folder" size="sm" />}>
              {(mark) => <ProjectIcon name={group().name} mark={mark()} size="xs" />}
            </If>
            <Text class="max-w-64 truncate text-xs text-muted-foreground">{`In group ${group().name}`}</Text>
            <Button size="icon-micro" variant="ghost-muted" icon="x" hint="Start it on its own" onPress={() => setDraftGroup(keyOf(props), null)} />
          </View>
        )}
      </If>
    </View>
  );
}

/** True once a server said so, not while its list is still to come. */
export const hasNoProjects = () => sidebarData().summary().empty === "noProjects";

/** Before there is any project: the two ways to begin. */
export function NoProjects() {
  return (
    <EmptyState
      title="What should we work on?"
      description="Add a project, or start without one."
      actions={
        <>
          <Button size="sm" icon="plus" label="Add project" onPress={() => addProject()} />
          <Button size="sm" variant="outline" icon="message-square" label="Start without a project" onPress={() => runCommand("chat.newWithoutProject")} />
        </>
      }
    />
  );
}
