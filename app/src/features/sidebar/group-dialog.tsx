// "Edit group…": the name, icon and color of a thread group.
import { signal, Text, untracked } from "nsh";
import { Button, Dialog, Field, firstMark, Input, MarkPicker, type ProjectMark } from "../../ui";
import { sidebarData, type GroupRow } from "./data";

interface Asked {
  /** The key of the heading's row. */
  key: string;
  name: string;
  icon: ProjectMark | null;
}

const LONGEST = 80;
const asked = signal<Asked | null>(null);
export const askGroup = (key: string, row: GroupRow) => asked.set({ key, name: row.name, icon: row.icon ?? null });

function Form(props: { asked: Asked }) {
  const { key, name: before, icon: chosen } = untracked(() => props.asked);
  const name = signal(before);
  const icon = signal(chosen);
  const saving = signal(false);
  const failure = signal<string | null>(null);
  const problem = () => {
    const mark = icon();
    return mark ? sidebarData().iconProblem(mark) : null;
  };
  const ready = () => name().trim() !== "" && problem() === null;
  const close = () => asked.set(null);
  const save = async () => {
    if (!untracked(ready) || untracked(saving)) return;
    saving.set(true);
    failure.set(null);
    try {
      await sidebarData().editGroup(key, untracked(name).trim(), untracked(icon));
      close();
    } catch (error) {
      failure.set(error instanceof Error ? error.message : String(error));
      saving.set(false);
    }
  };
  return (
    <Dialog
      open
      size="lg"
      title="Edit group"
      description="Change the group's name, icon, and color."
      dismissible={!saving()}
      onOpenChange={(open) => !open && close()}
      footer={
        <>
          <If when={icon()}><Button variant="ghost-destructive" label="Remove icon" disabled={saving()} onPress={() => icon.set(null)} /></If>
          <Button variant="outline" label="Cancel" disabled={saving()} onPress={close} />
          <Button label="Save" loading={saving()} disabled={!ready()} onPress={() => void save()} />
        </>
      }
    >
      <Field label="Name">
        <Input accessibilityLabel="Name" autoFocus value={name()} invalid={name().trim() === ""} onChange={(text) => name.set(text.slice(0, LONGEST))} onSubmit={() => void save()} />
      </Field>
      <If when={icon()} else={<Button variant="outline" size="sm" class="self-start" icon="plus" label="Choose an icon" onPress={() => icon.set(firstMark)} />}>
        {(mark) => <MarkPicker name={name()} value={mark()} problem={problem()} onChange={icon.set} />}
      </If>
      <If when={failure()}>{(text) => <Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{`Not saved: ${text()}`}</Text>}</If>
    </Dialog>
  );
}

export function GroupDialog() {
  return <If when={asked()}>{(at) => <Form asked={at()} />}</If>;
}
