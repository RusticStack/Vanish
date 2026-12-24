// Adding a project: a folder of a server, a clone of a repository, or a new folder.
import { List, signal, Text, untracked, View } from "nsh";
import { client, navigate, registerCommands } from "../../shell/api";
import { Button, cx, Dialog, Field, focusRing, Icon, Input, onPhone, phone, Select, Spinner, Tabs, toast } from "../../ui";
import { adding, chooseFolder, type NewProjectListing } from "./add-data";
import { whenCloned } from "./clones";
import { ElsewhereDialog, startElsewhere } from "./elsewhere";

export interface AddedProject {
  server: string;
  projectId: string;
}

export interface AddProjectProps {
  open: boolean;
  /** The server whose folders are shown; left out, the one of this computer. */
  server?: string;
  /** What it opens with. Default "folder"; the user can go to the others from there. */
  start?: "folder" | "clone" | "new";
  /** The address "Clone" opens with. */
  repository?: string;
  /** A project of another server that `server` gets: the address of its repository and the files Git ignores are filled in. */
  project?: AddedProject;
  /** It is there now, or was already: a folder that is a project is not added twice. While `cloning`, its repository is still on its way. */
  onAdded: (project: AddedProject, cloning: boolean) => void;
  /** Asked to close, also after `onAdded`: set `open` to false. */
  onClose: () => void;
}

type Way = "folder" | "clone" | "new";
const ways = [
  { value: "folder", label: "Local folder" },
  { value: "clone", label: "Clone" },
  { value: "new", label: "New project" },
];
const isWay = (value: string): value is Way => ways.some((way) => way.value === value);
const reason = (error: unknown) => (error instanceof Error ? error.message : String(error));
// Typing asks the server once it rests, so that a long path is not twenty questions.
const REST = 120;

function FolderLine(props: { name: string; up?: boolean; onPress: () => void }) {
  return (
    <View
      class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
      role="button"
      focusable
      accessible
      accessibilityLabel={props.up ? "Up one folder" : props.name}
      onPress={() => props.onPress()}
    >
      <Icon name={props.up ? "corner-left-up" : "folder"} size="sm" />
      <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{props.up ? ".." : props.name}</Text>
    </View>
  );
}

/** The folders in the typed path. */
function Folders(props: { listing: NewProjectListing | null; failed: boolean; onGo: (path: string) => void; onRetry: () => void }) {
  return (
    <View class="h-56 rounded-lg border border-border p-1">
      <If
        when={props.listing}
        else={
          <View class="flex-1 items-center justify-center">
            <If when={props.failed} else={<Spinner size="sm" tone="muted" label="Reading folders" />}>
              <Button variant="outline" size="sm" label="Try again" onPress={() => props.onRetry()} />
            </If>
          </View>
        }
      >
        {(shown) => (
          <>
            <If when={shown().up}>{(up) => <FolderLine name=".." up onPress={() => props.onGo(up())} />}</If>
            <List
              keyboardShouldPersistTaps="handled"
              each={shown().folders}
              keyExtractor={(folder) => folder.path}
              estimatedItemSize={32}
              class="min-h-0 flex-1"
              accessibilityLabel="Folders"
              empty={() => <Text class="px-2 py-2 text-xs text-muted-foreground">{shown().missing ? "This folder is not there yet. Adding it makes it." : "No folders in here."}</Text>}
            >
              {(folder) => <FolderLine name={folder().name} onPress={() => props.onGo(folder().path)} />}
            </List>
          </>
        )}
      </If>
    </View>
  );
}

async function create(server: string, name: string) {
  const { projectId, path, problem } = await adding().create(server, name);
  // The project is there all the same.
  if (problem) toast({ type: "warning", title: `Created ${name} without a first commit`, description: `${problem} The project is in ${path}.` });
  return projectId;
}

function Form(props: AddProjectProps) {
  const servers = () => client().connections();
  const server = signal(untracked(() => props.server ?? servers()[0]?.server ?? ""));
  const way = signal<Way>(untracked(() => props.start ?? "folder"));
  const path = signal(untracked(() => adding().home(server())));
  const name = signal("");
  const repository = signal(untracked(() => props.repository ?? ""));
  const listing = signal<NewProjectListing | null>(null);
  const busy = signal(false);
  const problem = signal<string | null>(null);
  let asked = 0;
  let timer: number | null = null;

  const look = async () => {
    const turn = ++asked;
    try {
      const found = await adding().browse(untracked(server), untracked(path));
      if (turn !== asked) return;
      listing.set(found);
      problem.set(null);
    } catch (error) {
      if (turn !== asked) return;
      listing.set(null);
      problem.set(reason(error));
    }
  };
  const go = (to: string, now = true) => {
    path.set(to);
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => void look(), now ? 0 : REST);
  };
  void look();

  // The dialog of the system shows the folders of this computer only.
  const isHere = () => !onPhone() && servers().length > 0 && server() === adding().here();
  const choosing = signal(false);
  const choose = async () => {
    if (untracked(choosing)) return;
    choosing.set(true);
    try {
      const folder = await chooseFolder();
      // With a separator at its end the list shows what is in it.
      if (folder) go(/[\\/]$/.test(folder) ? folder : folder + (folder.includes("\\") ? "\\" : "/"));
    } catch (error) {
      problem.set(reason(error));
    } finally {
      choosing.set(false);
    }
  };

  const root = () => adding().newProjectsFolder(server());
  const ready = () => {
    if (!server()) return false;
    if (way() === "new") return name().trim() !== "";
    return path().trim() !== "" && (way() === "folder" || repository().trim() !== "");
  };
  const verb = () => (way() === "clone" ? "Clone" : way() === "new" ? "Create" : listing()?.missing ? "Create & Add" : "Add");
  const submit = async () => {
    if (!untracked(ready) || untracked(busy)) return;
    busy.set(true);
    problem.set(null);
    try {
      const at = untracked(server);
      const into = untracked(path).trim();
      const kind = untracked(way);
      const projectId =
        kind === "folder" ? await adding().addFolder(at, into)
        : kind === "clone" ? await adding().cloneRepository(at, untracked(repository).trim(), into)
        : await create(at, untracked(name).trim());
      props.onAdded({ server: at, projectId }, kind === "clone");
      props.onClose();
    } catch (error) {
      // What was typed stays, so it can be tried again.
      problem.set(reason(error));
      busy.set(false);
    }
  };

  return (
    <Dialog
      open
      size="lg"
      title="Add project"
      description="Open a folder or clone a repository."
      dismissible={!busy()}
      onOpenChange={(open) => !open && props.onClose()}
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={busy()} onPress={() => props.onClose()} />
          <Button label={verb()} loading={busy()} disabled={!ready()} onPress={() => void submit()} />
        </>
      }
    >
      <View class="flex-row items-center justify-between gap-2">
        <Tabs variant="segmented" accessibilityLabel="How to add it" value={way()} tabs={ways} onChange={(value) => { if (isWay(value)) way.set(value); problem.set(null); }} />
        <If when={servers().length > 1}>
          <Select
            size="compact"
            accessibilityLabel="Server"
            value={server()}
            options={servers().map((item) => ({ value: item.server, label: item.label, icon: "server" as const, disabled: !item.connected }))}
            onChange={(value) => { server.set(value); go(adding().home(value)); }}
          />
        </If>
      </View>
      <If when={way() === "clone"}>
        <Field label="Repository" help="A Git address, or owner/name on GitHub.">
          <Input accessibilityLabel="Repository" autoFocus placeholder="https://github.com/owner/name" value={repository()} onChange={repository.set} onSubmit={() => void submit()} />
        </Field>
      </If>
      <If
        when={way() !== "new"}
        else={
          <Field label="Project name" help={`Starts a new Git repository${root() ? ` in ${root()}` : ""}.`} error={problem() ?? undefined}>
            <Input accessibilityLabel="Project name" autoFocus value={name()} onChange={name.set} onSubmit={() => void submit()} />
          </Field>
        }
      >
        <Field label={way() === "folder" ? "Folder" : "Goes in"} error={problem() ?? undefined}>
          <View class="flex-row items-center gap-2">
            <Input class="min-w-0 flex-1" accessibilityLabel={way() === "folder" ? "Folder" : "Goes in"} autoFocus={way() === "folder"} value={path()} onChange={(value) => go(value, false)} onSubmit={() => void submit()} />
            <If when={isHere()}>
              <Button variant="outline" label="Browse…" disabled={busy() || choosing()} onPress={() => void choose()} />
            </If>
          </View>
        </Field>
        <Folders listing={listing()} failed={problem() !== null} onGo={go} onRetry={() => void look()} />
      </If>
    </Dialog>
  );
}

export function AddProjectDialog(props: AddProjectProps) {
  // Made anew at each opening, so it never begins with what was typed before.
  return (
    <If when={props.open}>
      {() => {
        const { project, server } = untracked(() => ({ project: props.project, server: props.server }));
        const known = project && server ? startElsewhere(project, server) : null;
        return known ? (
          <ElsewhereDialog from={project!} to={server!} start={known} onAdded={props.onAdded} onClose={props.onClose} />
        ) : (
          <Form open server={props.server} start={props.start} repository={props.repository} onAdded={props.onAdded} onClose={props.onClose} />
        );
      }}
    </If>
  );
}

const goThere = (project: AddedProject) => navigate({ name: "draft", ...project });
const asked = signal<Omit<AddProjectProps, "open" | "onClose"> | null>(null);

/** Opens the dialog of the window and begins a chat in what was added. */
export const addProject = (start: NonNullable<AddProjectProps["start"]> = "folder") => asked.set({ start, onAdded: goThere });

/** The same with the address of a repository; `onAdded` runs in place of beginning a chat. */
export const askToClone = (repository: string, onAdded: AddProjectProps["onAdded"]) => asked.set({ start: "clone", repository, onAdded });

/** Adds a project of one server to another, and goes on there with `then` once its repository and files have arrived. */
export const addElsewhere = (project: AddedProject, server: string, then: (projectId: string) => void) =>
  asked.set({ project, server, onAdded: (added, cloning) => (cloning ? whenCloned(added.server, added.projectId, () => then(added.projectId)) : then(added.projectId)) });

/** `addProject` from a popover, which gives the focus back to its button at the end of its exit: the
 *  dialog comes after that. */
export function addProjectAfter() {
  let isAsked = false;
  return {
    ask: () => (isAsked = true),
    onClosed: () => {
      if (isAsked) addProject();
      isAsked = false;
    },
  };
}

/** Answers "Add project" wherever it is asked: the sidebar, the palette, the first screen. */
export function AddProjectHost() {
  registerCommands([
    { id: "project.add", title: "Add project…", icon: "folder-plus", keywords: ["open folder", "new project", "browse"], run: () => addProject() },
    { id: "project.clone", title: "Clone repository…", icon: "git-branch", keywords: ["add project"], run: () => addProject("clone") },
  ]);
  return (
    <AddProjectDialog
      open={asked() !== null}
      start={asked()?.start}
      repository={asked()?.repository}
      server={asked()?.server}
      project={asked()?.project}
      onAdded={(project, cloning) => untracked(asked)?.onAdded(project, cloning)}
      onClose={() => asked.set(null)}
    />
  );
}
