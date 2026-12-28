// The sidebar dialog and the agent's request confirm the same destination.
import { computed, signal, Text, untracked, View } from "nsh";
import type { ComposerHandoffAsk, ComposerHandoffPlace } from "vanish-native";
import { Button, Dialog, Field, Input, ScrollArea, Select } from "../ui";
import { draftValues, writePart } from "./draft-storage";

const NOTES = "vanish.move-note.";
const notes = draftValues<string | null>(NOTES, null, (_, cell, stored) => {
  if (untracked(cell) === null) cell.set(stored);
});

export function moveTarget(place: () => ComposerHandoffPlace | undefined, review: () => ComposerHandoffAsk | null, key: string) {
  const preview = computed(() => review()?.preview);
  const proposed = () => review()?.proposed ?? "";
  const note = computed(() => notes.read(key) ?? proposed());
  const loaded = signal(false);
  const failed = signal(false);
  const load = () => {
    failed.set(false);
    void notes.loaded(key).then(() => loaded.set(true), () => failed.set(true));
  };
  load();
  const edit = (value: string | null) => {
    const cell = notes.entry(key);
    cell.set(value);
    writePart(NOTES + key, () => untracked(cell) || null);
  };
  // An existing agent proposal can be longer. Preserve it until the user actually replaces it.
  const changed = () => note() !== proposed();
  const trouble = computed(() => changed() && note().length > 4000 ? "Keep the note to 4,000 characters." :
    proposed() && !note().trim() ? "Enter a note or keep the proposed instruction." : undefined);
  const valid = () => loaded() && !trouble();
  const take = () => {
    const original = note();
    const prompt = changed() ? original.trim() || null : null;
    const revision = preview()?.revision ?? null;
    return { prompt, revision, done: () => { if (untracked(note) === original) edit(null); } };
  };
  const projectId = signal<string | null>(null);
  const picked = signal<string | null>(null);
  const projects = computed(() => place()?.projects ?? []);
  const project = computed(() => projects().length === 1 ? projects()[0] : projects().find((one) => one.id === projectId()));
  const accounts = computed(() => (place()?.accounts ?? []).filter((one) => (one.projectId ?? null) === (project()?.id ?? null)));
  const account = computed(() => accounts().find((one) => !one.problem && (picked() === null ? one.suggested : one.selection === picked())));
  const chooseProject = (id: string | null) => {
    projectId.set(id);
    picked.set(null);
  };
  return { projects, project, accounts, account, chooseProject, chooseAccount: picked.set, reset: () => chooseProject(null),
    preview, proposed, note, changed, edit, take, loaded, failed, load, valid, trouble };
}

export function MoveTarget(props: { choice: ReturnType<typeof moveTarget>; disabled: boolean }) {
  const choices = () => props.choice;
  const accounts = () => choices().accounts();
  const details = signal(false);
  const unavailable = () => accounts().length > 0 && accounts().every((one) => !!one.problem);
  return (
    <View class="gap-2">
      <If when={choices().projects().length > 1}>
        <Select
          accessibilityLabel="Destination project"
          value={choices().project()?.id ?? null}
          placeholder="Choose a project"
          options={choices().projects().map((one) => ({ value: one.id, label: one.title, description: one.path }))}
          disabled={props.disabled}
          onChange={choices().chooseProject}
        />
      </If>
      <If when={choices().project()}>{(project) => (
        <Text class="text-sm text-muted-foreground">{project().title} · {project().path}</Text>
      )}</If>
      <If when={accounts().length > 0}>
        <Select
          accessibilityLabel="Destination account"
          placeholder="Choose an account"
          value={choices().account()?.selection ?? null}
          options={accounts().map((one) => ({
            value: one.selection,
            label: one.label + " · " + one.instanceId,
            description: one.problem ?? one.model,
            disabled: !!one.problem,
          }))}
          disabled={props.disabled}
          onChange={choices().chooseAccount}
        />
        <If when={choices().account()}>{(one) => (
          <Text class="text-sm text-muted-foreground">{one().label} · {one().instanceId} · {one().model}</Text>
        )}</If>
        <If when={unavailable()}>
          <Text class="text-sm text-warning-foreground">{accounts()[0]?.problem}</Text>
        </If>
      </If>
      <If when={choices().preview()}>{(preview) => (
        <>
          <View class="flex-row items-center gap-2">
            <View class="min-w-0 flex-1">
              <Text class="text-sm text-foreground">{preview().included}</Text>
              <Text class="text-xs text-muted-foreground">{`About ${preview().estimate} of working files`}</Text>
            </View>
            <Button size="sm" label="Review files" variant="outline" onPress={() => details.set(true)} />
          </View>
          <If when={details()}>
            <Dialog open size="lg" title="Files that move" onOpenChange={details.set}
              description="The size estimate excludes Git history, messages and attachments."
              footer={<Button label="Done" onPress={() => details.set(false)} />}>
              <ScrollArea class="min-h-0 shrink max-h-80" contentClass="gap-3">
                <Text class="text-sm font-medium text-foreground">{preview().included}</Text>
                <If when={preview().paths}><Text class="text-sm text-foreground">{preview().paths}</Text></If>
                <Text class="text-sm text-muted-foreground">{preview().omissions}</Text>
              </ScrollArea>
            </Dialog>
          </If>
        </>
      )}</If>
      <If when={!choices().preview()}>
        <Text class="text-xs text-warning-foreground">No file preview is available. Nonignored untracked files can travel with the checkout.</Text>
      </If>
      <If when={choices().failed()}>
        <Button size="sm" variant="outline" label="Retry loading note" onPress={choices().load} />
      </If>
      <Field label="Continuation note" error={choices().trouble()}>
        <Input multiline accessibilityLabel="Continuation note" placeholder="Optional instructions for the first turn"
          disabled={props.disabled || !choices().loaded()} value={choices().note()} onChange={choices().edit} />
      </Field>
      <If when={choices().changed() && choices().proposed()}>
        <Button size="sm" variant="ghost" label="Keep proposed instruction" disabled={props.disabled} onPress={() => choices().edit(null)} />
      </If>
    </View>
  );
}
