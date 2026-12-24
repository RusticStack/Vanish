// The folders that belong to a project, and the commands its file runs for worktrees.
import { signal, Text, untracked, View } from "nsh";
import { Button as Press } from "nsh/base";
import type { ProjectFolder } from "vanish-native";
import { attempt } from "../../../shell/api";
import { Badge, Button, cx, Dialog, focusRing, Icon, Input, phone, ScrollArea, SettingsGroup, SettingsRow } from "../../../ui";
import { ask, errorText } from "../asked";
import { Unanswered } from "../servers";
import { settingsData } from "../source";
import type { At } from "./use";

const states = { git: "Git repository", plain: "Folder", missing: "Missing" } as const;

interface FolderDialogProps {
  server: string;
  title: string;
  description: string;
  /** What the button says. */
  action: string;
  /** The text at first: a folder, with a separator at its end. */
  start: string;
  /** What went wrong is said in the dialog, which then stays. */
  onChoose: (path: string) => Promise<unknown>;
  onClose: () => void;
}

/** Asks for a folder on a server's computer. */
export function FolderDialog(props: FolderDialogProps) {
  const data = settingsData().ProjectDetails;
  const typed = signal(untracked(() => props.start));
  // Asked for the folder that the text names so far, not for every letter.
  const parent = () => typed().replace(/[^\\/]*$/, "");
  const inside = ask(() => data.browse(props.server, parent()));
  const saving = signal(false);
  const failure = signal<string | null>(null);
  const start = () => typed().slice(parent().length).toLowerCase();
  const shown = () => (inside.value()?.folders ?? []).filter((folder) => folder.name.toLowerCase().startsWith(start()));
  const add = async () => {
    const path = untracked(typed).trim();
    if (path === "" || untracked(saving)) return;
    saving.set(true);
    failure.set(null);
    try {
      await props.onChoose(path);
      props.onClose();
    } catch (error) {
      failure.set(errorText(error));
      saving.set(false);
    }
  };
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={props.title}
      description={props.description}
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button label={props.action} loading={saving()} disabled={typed().trim() === ""} onPress={() => void add()} />
        </>
      }
    >
      <View class="gap-3">
        <Input accessibilityLabel="Folder" autoFocus value={typed()} invalid={failure() !== null} onChange={typed.set} onSubmit={() => void add()} />
        <ScrollArea class="h-56 rounded-xl border border-border" contentClass="p-1">
          <If when={inside.value()} else={<Unanswered title="Could not read the folder" error={inside.error()} rows={3} onRetry={() => void inside.again()} />}>
            {(listing) => (
              <View>
                <If when={listing().up}>
                  {(up) => (
                    <Press class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)} accessibilityLabel="The folder above" onPress={() => typed.set(up())}>
                      <Icon name="corner-left-up" />
                      <Text class="text-sm text-muted-foreground">..</Text>
                    </Press>
                  )}
                </If>
                <Each of={shown()} key={(folder) => folder.path}>
                  {(folder) => (
                    <Press class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)} accessibilityLabel={folder().name} onPress={() => typed.set(folder().path)}>
                      <Icon name="folder" />
                      <Text class="min-w-0 flex-1 text-sm text-foreground truncate">{folder().name}</Text>
                    </Press>
                  )}
                </Each>
                <If when={shown().length === 0}>
                  <Text class="px-2 py-4 text-sm text-muted-foreground">{listing().missing ? "This folder is not there." : "No folders here."}</Text>
                </If>
              </View>
            )}
          </If>
        </ScrollArea>
        <If when={failure()}><Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{failure()!}</Text></If>
      </View>
    </Dialog>
  );
}

export function Folders(props: { at: At }) {
  const data = settingsData().ProjectDetails;
  const folders = ask(() => data.folders(props.at.server, props.at.project));
  const adding = signal(false);
  const take = async (failure: string, answer: Promise<ProjectFolder[]>) => {
    void attempt(failure, answer.then(folders.put));
  };
  return (
    <SettingsGroup title="Repositories and folders" description="The files, changes and pull requests of every folder here show in this project.">
      <If when={folders.value()} else={<Unanswered title="Could not read the folders" error={folders.error()} rows={2} onRetry={() => void folders.again()} />}>
        {(rows) => (
          <View>
            <Each of={rows()} key={(folder) => folder.path}>
              {(folder) => (
                <View class="min-h-12 flex-row items-center gap-3 border-t border-border px-4 py-2 first:border-t-0" role="group" accessibilityLabel={folder().shown}>
                  <Icon name={folder().state === "git" ? "folder-git-2" : "folder"} />
                  <View class="min-w-0 flex-1 gap-0.5">
                    <View class="flex-row items-center gap-1.5">
                      <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{folder().name}</Text>
                      <Badge class="self-center" variant={folder().state === "missing" ? "warning" : "outline"} label={states[folder().state]} />
                      <If when={folder().offered}><Badge class="self-center" variant="outline" label="In the workspace file" /></If>
                    </View>
                    <Text class="font-mono text-xs text-muted-foreground truncate">{folder().shown}</Text>
                  </View>
                  <If when={folder().offered}>
                    <Button variant="outline" size="sm" label="Add" accessibilityLabel={`Add ${folder().name}`} onPress={() => void take("Could not add the folder", data.addFolder(props.at.server, props.at.project, folder().path))} />
                  </If>
                  <If when={!folder().fixed && !folder().offered}>
                    <Button variant="ghost-muted" size="icon-sm" icon="x" accessibilityLabel={`Take ${folder().name} out of the project`} hint="Take it out of the project" onPress={() => void take("Could not take the folder out", data.removeFolder(props.at.server, props.at.project, folder().path))} />
                  </If>
                </View>
              )}
            </Each>
            <SettingsRow title="Add a folder" description="A repository or a plain folder on the same computer. Nothing in it is moved.">
              <Button variant="outline" size="sm" icon="plus" label="Add" accessibilityLabel="Add a folder" onPress={() => adding.set(true)} />
            </SettingsRow>
          </View>
        )}
      </If>
      <If when={adding()}>
        <FolderDialog
          server={props.at.server}
          title="Add a folder"
          description="Its files, changes and pull requests then show in this project too."
          action="Add folder"
          start={data.beside(props.at.server, props.at.project)}
          onChoose={async (path) => folders.put(await data.addFolder(props.at.server, props.at.project, path))}
          onClose={() => adding.set(false)}
        />
      </If>
    </SettingsGroup>
  );
}

/** Only there when the project's file names such commands. */
export function LayoutCommands(props: { at: At }) {
  const data = settingsData().ProjectDetails;
  const commands = ask(() => data.layout(props.at.server, props.at.project));
  const saving = signal<string | null>(null);
  const approve = async (kind: "create" | "remove", command: string, approved: boolean) => {
    saving.set(kind);
    await attempt(approved ? "Could not approve the command" : "Could not take the approval back", data.approve(props.at.server, props.at.project, kind, command, approved).then(commands.put));
    saving.set(null);
  };
  return (
    <If when={commands.error() !== null || (commands.value()?.length ?? 0) > 0}>
      <SettingsGroup title="Worktree commands" description="The project's file replaces how worktrees are made or removed. Such a command runs only after you approve it, and again after it changes.">
        <If when={commands.value()} else={<Unanswered title="Could not read the project's file" error={commands.error()} onRetry={() => void commands.again()} />}>
          {(rows) => (
            <Each of={rows()} key={(row) => row.kind}>
              {(row) => (
                <SettingsRow
                  title={row().title}
                  description={row().about}
                  mark={<Badge class="self-center" variant={row().approved ? "success" : "warning"} label={row().approved ? "Approved" : "Needs approval"} />}
                  below={<Text class="rounded-lg bg-muted px-3 py-2 font-mono text-xs text-foreground select-text">{row().command}</Text>}
                >
                  <Button
                    variant="outline"
                    size="sm"
                    label={row().approved ? "Take back" : "Approve"}
                    accessibilityLabel={row().approved ? `Take back the approval: ${row().title}` : `Approve: ${row().title}`}
                    loading={saving() === row().kind}
                    onPress={() => void approve(row().kind, row().command, !row().approved)}
                  />
                </SettingsRow>
              )}
            </Each>
          )}
        </If>
      </SettingsGroup>
    </If>
  );
}
