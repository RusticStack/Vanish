// Lets a thread go on on another computer, with its conversation and its code.
import { computed, signal, Text, untracked, View } from "nsh";
import { attempt, findThread, type ChatRef } from "../../shell/api";
import { movingAway } from "../../shell/moved";
import { Button, Dialog, RadioGroup, Select, Spinner } from "../../ui";
import { addElsewhere } from "./add-project";
import { sidebarData, type ThreadPlace } from "./data";

const isOpen = (place: ThreadPlace) => place.problem === null || place.addTo !== null;

function Form(props: { chat: ChatRef }) {
  const chat = untracked(() => props.chat);
  const places = signal<readonly ThreadPlace[] | null>(null);
  const picked = signal<string | null>(null);
  const project = signal<string | null>(null);
  const busy = signal(false);
  const problem = signal<string | null>(null);
  const say = (error: unknown) => problem.set(error instanceof Error ? error.message : String(error));
  const close = () => movingAway.set(null);
  void sidebarData().places(chat).then(places.set, say);

  const open = computed(() => (places() ?? []).filter(isOpen));
  const place = computed(() => open().find((one) => one.environmentId === picked()) ?? (open().length === 1 ? open()[0] : undefined));
  const projects = () => place()?.projects ?? [];
  const chosen = () => projects().find((one) => one.id === project());
  const ready = () => place() !== undefined && (projects().length === 0 || chosen() !== undefined);
  const move = async () => {
    const [to, into] = untracked(() => [place(), chosen()]);
    if (!to || !untracked(ready) || untracked(busy)) return;
    const projectId = untracked(() => findThread(chat)?.projectId);
    if (to.addTo !== null && projectId) {
      close();
      addElsewhere({ server: chat.server, projectId }, to.addTo, (added) => void attempt("Could not move the thread", sidebarData().moveAway(chat, to.environmentId, added)));
      return;
    }
    busy.set(true);
    problem.set(null);
    try {
      await sidebarData().moveAway(chat, to.environmentId, into?.id ?? null);
      close();
    } catch (error) {
      say(error);
      busy.set(false);
    }
  };
  return (
    <Dialog
      open
      title="Continue on another machine"
      description="The thread moves with its conversation and its code, including commits you have not pushed and uncommitted changes. This copy becomes read-only."
      dismissible={!busy()}
      onOpenChange={(open) => !open && close()}
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={busy()} onPress={close} />
          <Button label={place()?.addTo ? "Add project and move" : place() ? `Move to ${place()!.label}` : "Move thread"} loading={busy()} disabled={!ready()} onPress={() => void move()} />
        </>
      }
    >
      <If when={places() === null && problem() === null}>
        <View class="flex-row items-center gap-2">
          <Spinner size="sm" tone="muted" />
          <Text class="text-sm text-muted-foreground">Asking your other machines…</Text>
        </View>
      </If>
      <If when={places()?.length === 0}>
        <Text class="text-sm text-muted-foreground">None of your other machines answers right now.</Text>
      </If>
      <If when={(places()?.length ?? 0) > 0}>
        <RadioGroup
          accessibilityLabel="Machine to continue on"
          value={place()?.environmentId ?? ""}
          options={(places() ?? []).map((one) => ({ value: one.environmentId, label: one.label, description: one.problem ?? undefined, disabled: !isOpen(one) }))}
          onChange={(id) => {
            picked.set(id);
            project.set(null);
          }}
        />
      </If>
      <If when={projects().length > 0}>
        <Select
          accessibilityLabel="Project"
          value={chosen()?.id ?? null}
          placeholder="Choose a project"
          options={projects().map((one) => ({ value: one.id, label: one.title, description: one.path }))}
          onChange={project.set}
        />
      </If>
      <If when={problem()}>{(text) => <Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="assertive">{text()}</Text>}</If>
    </Dialog>
  );
}

export function PlaceDialog() {
  return <If when={movingAway()}>{(chat) => <Form chat={chat()} />}</If>;
}
