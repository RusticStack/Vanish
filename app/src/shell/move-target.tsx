// The sidebar dialog and the agent's request confirm the same destination.
import { computed, signal, Text, View } from "nsh";
import type { ComposerHandoffPlace } from "vanish-native";
import { Select } from "../ui";

export function moveTarget(place: () => ComposerHandoffPlace | undefined) {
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
  return { projects, project, accounts, account, chooseProject, chooseAccount: picked.set, reset: () => chooseProject(null) };
}

export function MoveTarget(props: { choice: ReturnType<typeof moveTarget>; disabled: boolean }) {
  const choices = () => props.choice;
  const accounts = () => choices().accounts();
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
    </View>
  );
}
