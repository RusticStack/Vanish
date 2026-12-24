// All projects, or the name, look, folders and actions of the chosen one.
import { computed, List, signal, Text, untracked, View } from "nsh";
import { Button as Press } from "nsh/base";
import type { ProjectCheckout, ProjectInfo } from "vanish-native";
import { attempt, client, confirm, findProject, hasSettingsPage, navigate, projectGrouping, runCommand, setGroupingRule, type Project } from "../../shell/api";
import { Badge, Button, cx, EmptyState, focusRing, Icon, Input, onPhone, ProjectIcon, SettingsGroup, SettingsRow, Switch } from "../../ui";
import { entryOf } from "./catalogue";
import { ModelRow } from "./models";
import { DamagedFiles } from "./damaged-file";
import { PageColumn } from "./page";
import { Actions } from "./projects/actions";
import { Checkouts } from "./projects/checkouts";
import { Folders, LayoutCommands } from "./projects/folders";
import { IconDialog } from "./projects/icon";
import { forAll, projectOf, projectValue, type At } from "./projects/use";
import { SettingRow } from "./row";
import { scope, serverInText, serverName, setScope } from "./scope";
import { ScopeBar } from "./ScopeBar";
import { AwayRow, LoadingRows, serversInView } from "./servers";
import { settingsData } from "./source";
import { Target } from "./target";

const several = () => client().connections().length > 1;
const connected = (server: string) => client().connections().find((entry) => entry.server === server)?.connected ?? false;

function ProjectLine(props: { project: Project }) {
  const details = projectValue(settingsData().ProjectDetails, () => ({ server: props.project.server, project: props.project.id }));
  return (
    <Press
      class={cx("min-h-13 flex-row items-center gap-3 border-t border-border px-4 py-2 hover:bg-muted", focusRing)}
      accessibilityLabel={`Settings of ${props.project.title}`}
      onPress={() => setScope({ server: props.project.server, project: props.project.id })}
    >
      <ProjectIcon name={props.project.title} src={details()?.picture ?? undefined} mark={details()?.mark} size="md" />
      <View class="min-w-0 flex-1 gap-0.5">
        <View class="flex-row items-center gap-1.5">
          <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{props.project.title}</Text>
          <If when={details()?.pinned}><Badge class="self-center" variant="outline" label="Pinned" /></If>
          <If when={details()?.archived}><Badge class="self-center" variant="outline" label="Archived" /></If>
        </View>
        <Text class="text-xs text-muted-foreground truncate">{several() ? `${serverName(props.project.server)} · ${props.project.path}` : props.project.path}</Text>
      </View>
      <Icon name="chevron-right" />
    </Press>
  );
}

function AllProjects() {
  const projects = () => client().projects().filter((project) => !scope().server || project.server === scope().server);
  return (
    <>
      <Target id="projects">
        <SettingsGroup title="Your projects">
          <SettingsRow title="Add a project" description={onPhone() ? "A folder on your computer, or a repository to clone." : "A folder on this computer or on a server, or a repository to clone."}>
            <Button variant="outline" size="sm" icon="plus" label="Add project" onPress={() => runCommand("project.add")} />
          </SettingsRow>
          {hasSettingsPage("orca") ? (
            <SettingsRow title="Bring projects over from Orca" description="Takes over its projects, worktrees and chats. Orca keeps its own.">
              <Button variant="outline" size="sm" label="Open" accessibilityLabel="Open the import from Orca" onPress={() => navigate({ name: "settings", page: "orca" })} />
            </SettingsRow>
          ) : null}
          <List each={projects()} viewport="parent" keyExtractor={(project) => `${project.server}/${project.id}`} accessibilityLabel="Your projects">
            {(project) => <ProjectLine project={project()} />}
          </List>
          <If when={projects().length === 0}>
            <View class="border-t border-border">
              <EmptyState icon="folder" title="No projects yet" description="Add a folder to let agents work in it." />
            </View>
          </If>
        </SettingsGroup>
      </Target>
      <Target id="project-actions">
        <Each of={serversInView()} key={(connection) => connection.server}>
          {(connection) => {
            const server = untracked(connection).server;
            return (
              <If
                when={connection().connected}
                else={
                  <SettingsGroup title={`Default actions on ${serverInText(server)}`}>
                    <AwayRow label={connection().label} />
                  </SettingsGroup>
                }
              >
                <Actions
                  server={server}
                  project={null}
                  title={several() ? `Default actions on ${serverInText(server)}` : "Default actions"}
                  description="Every project has these actions until it gets a list of its own."
                />
              </If>
            );
          }}
        </Each>
      </Target>
    </>
  );
}

function NameControl(props: { title: string; rename: (title: string) => Promise<void> }) {
  const typed = signal<string | null>(null);
  let saving = false;
  const commit = async () => {
    const text = untracked(typed)?.trim();
    if (text === undefined || saving) return;
    if (text !== "" && text !== untracked(() => props.title)) {
      saving = true;
      const saved = await attempt("Could not rename the project", props.rename(text));
      saving = false;
      // What could not be saved stays in the field.
      if (!saved) return;
    }
    typed.set(null);
  };
  return (
    <Input
      class="w-64"
      accessibilityLabel="Name"
      value={typed() ?? props.title}
      onChange={typed.set}
      onSubmit={() => void commit()}
      onBlur={() => void commit()}
      onKeyDown={(key) => {
        if (key === "Escape") typed.set(null);
      }}
    />
  );
}

const threadsOf = (checkouts: readonly ProjectCheckout[]) => {
  const count = checkouts.reduce((sum, one) => sum + one.threads, 0);
  return count === 1 ? "1 thread" : `${count} threads`;
};

function ThisProject(props: { at: At; details: ProjectInfo }) {
  const data = settingsData().ProjectDetails;
  const { server, project } = props.at;
  const choosing = signal(false);
  const isThis = (one: At) => one.server === server && one.project === project;
  const group = computed(() => {
    // Asked again when this project changes, or one on any other server.
    const { title, path, pinned, archived, threads } = props.details;
    client().projects();
    const { grouping, groupingRules } = projectGrouping();
    const alone = { title, pinned, archived, checkouts: [{ server, project, path, checkout: `${server}:${path}`, threads }] };
    return data.group(server, project, grouping, groupingRules) ?? alone;
  });
  const checkouts = () => group().checkouts;
  const shared = () => checkouts().length > 1;
  const title = () => (shared() ? group().title : props.details.title);
  // Two projects can share a folder; the checkouts name only the newer one.
  const all = () => (checkouts().some(isThis) ? checkouts() : [props.at, ...checkouts()]);
  const change = (work: (at: At) => Promise<void>) => forAll(untracked(all), work);
  const look = () => {
    const { mark, file } = props.details;
    if (file) return `The picture ${file}.`;
    return mark ? "Chosen by you." : props.details.picture ? "The picture the project brings along." : "The letters of its name.";
  };
  const remove = async (gone: readonly ProjectCheckout[]) => {
    const name = untracked(title);
    const one = gone.length === 1 ? gone[0] : undefined;
    const left = untracked(checkouts).filter((checkout) => !gone.includes(checkout));
    const threads = threadsOf(gone);
    const none = threads === "0 threads";
    const agreed = await confirm(
      one && left.length > 0
        ? { title: `Remove ${name} from ${serverInText(one.server)}?`, description: `${none ? `${one.path} goes` : `${one.path} and its ${threads} go`} from Vanish, the other checkouts stay. The files on the disk are not touched. This cannot be undone.`, confirmLabel: "Remove checkout", destructive: true }
        : one
          ? { title: `Remove ${name}?`, description: `${none ? "The project goes" : `The project and its ${threads} go`} from Vanish. The files on the disk are not touched. This cannot be undone.`, confirmLabel: "Remove project", destructive: true }
          : { title: `Remove ${name} everywhere?`, description: `${none ? `Its ${gone.length} checkouts go` : `Its ${gone.length} checkouts and ${threads} go`} from Vanish, on every server. The files on the disk are not touched. This cannot be undone.`, confirmLabel: "Remove all", destructive: true },
    );
    if (!agreed) return;
    // This page lives as long as its own checkout, which therefore goes last.
    for (const checkout of [...gone].sort((a, b) => Number(isThis(a)) - Number(isThis(b)))) {
      const what = gone.length > 1 ? `Could not remove the project from ${serverInText(checkout.server)}` : "Could not remove the project";
      if (!(await attempt(what, data.remove(checkout.server, checkout.project)))) return;
      setGroupingRule(checkout.checkout, null);
      if (isThis(checkout)) setScope(left[0] ? { server: left[0].server, project: left[0].project } : { server });
    }
  };
  return (
    <>
      <SettingsGroup title="Project">
        <SettingsRow title="Name" description={shared() ? "What the sidebar and the lists call it, on every server. The folders keep their names." : "What the sidebar and the lists call it. The folder keeps its name."}>
          <NameControl title={title()} rename={(text) => change((at) => data.rename(at.server, at.project, text))} />
        </SettingsRow>
        <SettingsRow title="Icon" description={look()}>
          <View class="flex-row items-center gap-3">
            <ProjectIcon name={title()} src={props.details.picture ?? undefined} mark={props.details.mark} size="lg" />
            <Button variant="outline" size="sm" label="Choose" accessibilityLabel="Choose an icon" onPress={() => choosing.set(true)} />
          </View>
        </SettingsRow>
        <SettingsRow title="Pin the project" description="Pinned projects come first where you pick a project.">
          <Switch accessibilityLabel="Pin the project" checked={group().pinned} onChange={(pinned) => void attempt("Could not pin the project", change((at) => data.setPinned(at.server, at.project, pinned)))} />
        </SettingsRow>
        <SettingsRow title="Archive the project" description="It no longer shows where you pick a project. Its threads and files stay.">
          <Switch accessibilityLabel="Archive the project" checked={group().archived} onChange={(archived) => void attempt("Could not archive the project", change((at) => data.setArchived(at.server, at.project, archived)))} />
        </SettingsRow>
      </SettingsGroup>
      <SettingsGroup title="New threads">
        <ModelRow entry={entryOf("default-model")} none="Automatic" />
        <SettingRow entry={entryOf("new-threads")} />
      </SettingsGroup>
      <Target id="project-actions">
        <Actions server={server} project={project} title="Actions" description="Commands you run from the bar above a chat, or with a shortcut." />
      </Target>
      <Folders at={props.at} />
      <LayoutCommands at={props.at} />
      <Checkouts checkouts={checkouts()} onRemove={(checkout) => void remove([checkout])} />
      <SettingsGroup title="Remove">
        <SettingsRow
          title={shared() ? "Remove this project everywhere" : "Remove the project"}
          description={shared() ? `Deletes all ${checkouts().length} checkouts and their threads from Vanish, on every server. The files on the disk are not touched.` : "Deletes the project and its threads from Vanish. The files on the disk are not touched."}
        >
          <Button
            variant="destructive-outline"
            size="sm"
            label={shared() ? "Remove all" : "Remove"}
            accessibilityLabel={shared() ? "Remove the project everywhere" : "Remove the project"}
            onPress={() => void remove(untracked(checkouts))}
          />
        </SettingsRow>
      </SettingsGroup>
      <If when={choosing()}><IconDialog at={props.at} checkouts={all()} name={title()} details={props.details} onClose={() => choosing.set(false)} /></If>
    </>
  );
}

function OneProject(props: { at: At }) {
  const details = projectValue(settingsData().ProjectDetails, () => props.at);
  return (
    <If
      when={connected(props.at.server)}
      else={
        <SettingsGroup title={findProject(props.at.server, props.at.project)?.title ?? "Project"}>
          <AwayRow label={serverName(props.at.server)} />
        </SettingsGroup>
      }
    >
      <If when={details()} else={<SettingsGroup title="Project"><LoadingRows rows={5} /></SettingsGroup>}>
        {(shown) => <ThisProject at={props.at} details={shown()} />}
      </If>
    </If>
  );
}

export function ProjectsPage() {
  // One entry per project, so that another choice builds the page anew.
  const chosen = () => {
    const at = projectOf(scope());
    return at ? [at] : [];
  };
  return (
    <PageColumn>
      <ScopeBar />
      <DamagedFiles />
      <If when={chosen().length === 0}><AllProjects /></If>
      <Each of={chosen()} key={(at) => `${at.server}/${at.project}`}>{(at) => <OneProject at={at()} />}</Each>
    </PageColumn>
  );
}
